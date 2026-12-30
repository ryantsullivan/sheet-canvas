//! `export`: the workbook as a native Excel file, or a dashboard as one HTML file, written to the
//! project's `build/` folder. What the file cannot hold comes back as `notes`, and what is wrong with
//! the numbers as `warnings`. Only something that would let a stranger in, such as an access key, stops it.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use canvas_engine::tools::arg_str;
use canvas_engine::{Engine, ToolError, ToolOutput, ToolSpec};
use serde_json::{Value, json};
use sheet_import::Exported;
use sheet_kit::Severity;
use sheet_live::export::{ForFile, for_file_with};
use sheet_live::{Session, target};
use sheet_model::CellValue;
use sheet_model::cells::Content;
use sheet_trace::{Model, Scope};

use crate::kits::Kits;
use crate::tools::{book_kit, book_path, fonts, path_schema, refused};
use crate::{SheetModule, blocking, edits, git, numbers, offline, slashed};

pub const TOOLS: [&str; 1] = ["export"];

/// The most findings, and the most notes, of one answer.
const MOST: usize = 40;

pub fn specs() -> Vec<ToolSpec> {
    vec![ToolSpec::new(
        "export",
        "Export the workbook as a native Excel file (.xlsx), or one dashboard as an HTML file that works offline, to the project's `build/` folder. The Excel file has live formulas, names, tables, charts, number formats, conditional formats, data validation and the brand kit's look. Open comments become threads on their cells, with who wrote what and when. Returns the file's path, `notes` on what Excel cannot hold and what was done instead, and `warnings`: the serious findings of the audit. Text that looks like a well-known kind of access key stops the export.",
        json!({
            "type": "object",
            "properties": {
                "path": path_schema(),
                "comments": { "type": "boolean", "description": "Whether open comments go along on their cells. True unless you say otherwise; choose false for a file that leaves the team." },
                "dashboard": { "type": "string", "description": "The sheet of a dashboard, to save that as one HTML file (.html) instead of an Excel file. It opens in any browser without a connection, and its filters and controls work. Only the cells that the dashboard needs are in it, never comments. `cells` in the answer says so, or why all of the workbook is." },
            },
            "required": ["path"],
        }),
    )]
}

/// Where an export of `book` (a project path ending in `.sheet`) goes: `build/<path>.xlsx`.
fn out_path(book: &str) -> PathBuf {
    let stem = book.strip_suffix(".sheet").unwrap_or(book);
    Path::new("build").join(format!("{stem}.xlsx"))
}

/// Writes an export. A `build/` folder that this makes ignores all it holds; one that is already there
/// may hold files that git should see, so it is left as it is. Returns what to say about that.
fn write_out(root: &Path, file: &Path, bytes: &[u8]) -> std::io::Result<Option<String>> {
    let to = root.join(file);
    // A link in the project can lead anywhere.
    let there = to.ancestors().skip(1).find(|folder| folder.symlink_metadata().is_ok());
    let there = std::fs::canonicalize(there.unwrap_or(root))?;
    if !there.starts_with(std::fs::canonicalize(root)?) {
        return Err(std::io::Error::other("its folder is a link that leads out of the project"));
    }
    if !root.join("build").exists() {
        canvas_engine::docs::write_atomic(&root.join("build/.gitignore"), b"*\n")?;
    }
    canvas_engine::docs::write_atomic(&to, bytes)?;
    // 1 means that it is not ignored. Anything else is a folder without git.
    let ignored = git(root).args(["check-ignore", "-q", "--"]).arg(file).status();
    let seen = ignored.is_ok_and(|s| s.code() == Some(1));
    Ok(seen.then(|| {
        format!("Git does not ignore `{}` here, so take care not to commit it.", slashed(file))
    }))
}

/// Everything about an open workbook that its export needs, taken at one moment.
struct Taken {
    book: sheet_export::Book,
    notes: Vec<String>,
    warnings: Vec<Value>,
    more_warnings: usize,
    suggestions: usize,
    version: String,
    not_calculated: Option<String>,
}

/// The errors and failed checks of the workbook, and how many more there are.
fn warnings(session: &Session) -> (Vec<Value>, usize) {
    let model = Model::with_results(session.book(), session.kit(), session.results(), |at| {
        session.value_at(at)
    });
    let mut serious = sheet_trace::audit(&model, Scope::default());
    serious.retain(|finding| finding.severity == Severity::Error);
    let first = serious.iter().take(MOST).map(|f| numbers::describe(session, f)).collect();
    (first, serious.len().saturating_sub(MOST))
}

fn take(session: &Session, comments: bool) -> Taken {
    let (warnings, more_warnings) = warnings(session);
    let model = Model::with_results(session.book(), session.kit(), session.results(), |at| {
        session.value_at(at)
    });
    // Linked rows are ordinary tables there, and pivots are PivotTables or formulas.
    let native = sheet_export::native_pivots(&model);
    let ForFile { book, mut notes, results } = for_file_with(session, &native);
    let model = Model::with_results(&book, session.kit(), results, |at| session.value_at(at));
    let export = sheet_export::workbook_with(&model, comments, &session.cases(), &native);
    notes.extend(export.notes);
    Taken {
        book: export.book,
        notes,
        warnings,
        more_warnings,
        suggestions: session.suggestions().len(),
        version: session.version().to_string(),
        not_calculated: session.calc_problem().map(str::to_string),
    }
}

/// The workbook as a file that is written nowhere.
pub fn bytes(session: &Session) -> Result<Vec<u8>, ToolError> {
    sheet_export::write_xlsx(&take(session, true).book)
        .map_err(|why| ToolError::new(format!("The workbook could not be compared: {why}")))
}

impl SheetModule {
    pub(crate) async fn export(
        &self,
        engine: &Arc<Engine>,
        args: &Value,
    ) -> Result<ToolOutput, ToolError> {
        let path = book_path(arg_str(args, "path")?)?;
        let comments = match args.get("comments") {
            None | Some(Value::Null) => true,
            Some(Value::Bool(comments)) => *comments,
            Some(_) => return Err(ToolError::new("`comments` is true or false.")),
        };
        match args.get("dashboard") {
            None | Some(Value::Null) => {}
            Some(Value::String(sheet)) => {
                return self.export_dashboard(engine, path, sheet.clone()).await;
            }
            // Never the whole workbook where only a dashboard was meant.
            Some(_) => return Err(ToolError::new("`dashboard` is the name of a sheet.")),
        }
        let (search, of) = (self.kits.clone(), path.clone());
        let taken = self.on(engine, &path, move |session, _| {
            let note = book_kit(&Kits::find(&search), session).1;
            let mut taken = take(session, comments);
            let mark = edits::new_mark();
            taken.book.mark = Some(mark.clone());
            Ok((taken, note, mark, Exported::new(&of, session)))
        });
        let (taken, kit_note, mark, exported) = taken.await?;
        let state = engine.config.state_dir.clone();
        let tokens = [engine.token().to_string(), engine.public_page().1];
        let (root, file) = (self.root.clone(), out_path(&path));
        let to = file.clone();
        // The workbook is free again for the page while the file is written.
        let (mut taken, bytes) = blocking(move || {
            let found = leaks(&taken.book, &tokens, &root);
            if !found.secrets.is_empty() {
                return Err(ToolError::new(format!(
                    "Nothing was exported. {}",
                    found.secrets.join(" ")
                )));
            }
            let bytes = sheet_export::write_xlsx(&taken.book)
                .map_err(|why| ToolError::new(format!("The workbook was not exported: {why}")))?;
            let git = write_out(&root, &to, &bytes).map_err(|why| {
                // Excel keeps an open file to itself on Windows.
                let open = cfg!(windows) && why.kind() == std::io::ErrorKind::PermissionDenied;
                let next = if open { ". If it is open in Excel, close it there first" } else { "" };
                ToolError::new(format!("`{}` could not be written: {why}{next}", slashed(&to)))
            })?;
            let mut taken = taken;
            // The file is there and whole without it.
            if let Err(why) = edits::keep(&state, &mark, &exported, &bytes) {
                taken.notes.insert(0, format!(
                    "What was exported could not be kept, so changes made to the file in Excel will be \
                     compared with the workbook as it is then: {why}"
                ));
            }
            // First, so that they are never among the notes that are cut.
            taken.notes.splice(0..0, git.into_iter().chain(found.paths));
            Ok((taken, bytes.len()))
        })
        .await??;

        let more = taken.notes.len().saturating_sub(MOST);
        taken.notes.truncate(MOST);
        let mut out = json!({
            "path": path,
            "file": slashed(&file),
            "bytes": bytes,
            "version": taken.version,
            "notes": taken.notes,
            "warnings": taken.warnings,
        });
        if more > 0 {
            out["moreNotes"] = more.into();
        }
        if taken.more_warnings > 0 {
            out["moreWarnings"] = taken.more_warnings.into();
        }
        if taken.suggestions > 0 {
            out["openSuggestions"] = taken.suggestions.into();
        }
        if let Some(why) = taken.not_calculated {
            out["notCalculated"] = why.into();
        }
        if let Some(note) = kit_note {
            out["kitNote"] = note.into();
        }
        let problems = self.store.problems(&path);
        if !problems.is_empty() {
            out["problems"] = problems.into();
        }
        Ok(ToolOutput::json(out))
    }
}

impl SheetModule {
    /// One dashboard as a page that needs nothing else.
    async fn export_dashboard(
        &self,
        engine: &Arc<Engine>,
        path: String,
        sheet: String,
    ) -> Result<ToolOutput, ToolError> {
        let page = engine.config.web_dir.as_ref().map(|web| web.join(offline::PAGE));
        let page = page.filter(|page| page.is_file()).ok_or_else(|| {
            ToolError::new("The page for a dashboard file is missing from this build.")
        })?;
        let search = self.kits.clone();
        let book = path.clone();
        let taken = self.on(engine, &path, move |session, _| {
            let id = target::sheet(session, &sheet).map_err(refused)?;
            let kits = Kits::find(&search);
            let (kit, note) = book_kit(&kits, session);
            let taken = offline::take(session, &id, &book, &fonts(kit))?;
            Ok((taken, note, warnings(session), session.suggestions().len()))
        });
        let (taken, kit_note, (warnings, more_warnings), suggestions) = taken.await?;
        let tokens = [engine.token().to_string(), engine.public_page().1];
        let (root, file) = (self.root.clone(), out_path(&path).with_extension(""));
        // A sheet's id has no full stop, so no two dashboards share a file.
        let file = PathBuf::from(format!("{}.{}.html", file.display(), taken.sheet));
        let to = file.clone();
        let (taken, notes, bytes) = blocking(move || {
            let found = leaks_of(&taken.offline, &tokens, &root);
            if !found.secrets.is_empty() {
                return Err(ToolError::new(format!(
                    "Nothing was exported. {}",
                    found.secrets.join(" ")
                )));
            }
            let failed = |why: std::io::Error| {
                ToolError::new(format!("`{}` could not be written: {why}", slashed(&to)))
            };
            let html = taken.page(&std::fs::read_to_string(page).map_err(failed)?)?;
            let git = write_out(&root, &to, html.as_bytes()).map_err(failed)?;
            let mut notes: Vec<String> = git.into_iter().chain(found.paths).collect();
            notes.extend(taken.offline.notes.iter().cloned());
            Ok((taken, notes, html.len()))
        })
        .await??;
        let more = notes.len().saturating_sub(MOST);
        let cells = match &taken.offline.whole {
            None => {
                "Only what the dashboard needs is in the file. Whoever has the file can read it."
                    .to_string()
            }
            Some(why) => format!(
                "All cells of the workbook are in the file, and whoever has it can read them, because {why}."
            ),
        };
        let mut out = json!({
            "path": path,
            "dashboard": taken.name,
            "file": slashed(&file),
            "bytes": bytes,
            "version": taken.version,
            "cells": cells,
            "sheets": taken.offline.sheets,
            "notes": notes.iter().take(MOST).collect::<Vec<_>>(),
            "warnings": warnings,
        });
        if more > 0 {
            out["moreNotes"] = more.into();
        }
        if more_warnings > 0 {
            out["moreWarnings"] = more_warnings.into();
        }
        if suggestions > 0 {
            out["openSuggestions"] = suggestions.into();
        }
        if let Some(note) = kit_note {
            out["kitNote"] = note.into();
        }
        let problems = self.store.problems(&path);
        if !problems.is_empty() {
            out["problems"] = problems.into();
        }
        Ok(ToolOutput::json(out))
    }
}

/// What a file should not give away, as a sentence each.
#[derive(Default)]
struct Leaks {
    /// They open something, so they stop the export.
    secrets: Vec<String>,
    /// Folders of this computer, which are only told.
    paths: Vec<String>,
}

/// Goes through the texts of a file before it is written.
struct Search<'a> {
    tokens: &'a [String],
    folders: Vec<String>,
    found: Leaks,
}

impl<'a> Search<'a> {
    fn new(tokens: &'a [String], root: &Path) -> Self {
        let folders = [std::fs::canonicalize(root).ok(), std::path::absolute(root).ok()];
        let folders = folders.into_iter().flatten().map(|folder| folder.display().to_string());
        let folders = folders.flat_map(|folder| {
            // The long form of a Windows path, which nobody writes, is only how the system gives it.
            let plain = folder.strip_prefix(r"\\?\").unwrap_or(&folder);
            [plain.to_string(), plain.replace('\\', "/")]
        });
        let folders =
            folders.filter(|folder| folder != "/" && !folder.ends_with([':', '\\', '/'])).collect();
        Self { tokens, folders, found: Leaks::default() }
    }

    fn look(&mut self, place: &str, text: &str) {
        let found = &mut self.found;
        // What is told must not hold the key either.
        let hidden = secret(place, self.tokens).is_some();
        let place = if hidden { "Something named by the key itself" } else { place };
        if let Some(what) = secret(text, self.tokens) {
            let said = format!("{place} holds {what}. Take it out first.");
            // A chart or a filled formula can say the same thing many times.
            if found.secrets.len() < MOST && !found.secrets.contains(&said) {
                found.secrets.push(said);
            }
        } else if names_folder(text, &self.folders) && found.paths.len() < MOST {
            let said = format!("{place} names a folder of this computer, and so does the file.");
            if !found.paths.contains(&said) {
                found.paths.push(said);
            }
        }
    }

    /// Every text in a JSON file.
    fn look_in(&mut self, place: &str, value: &Value) {
        match value {
            Value::String(text) => self.look(place, text),
            Value::Array(all) => all.iter().for_each(|one| self.look_in(place, one)),
            Value::Object(all) => all.iter().for_each(|(key, one)| {
                self.look(place, key);
                self.look_in(place, one);
            }),
            _ => {}
        }
    }
}

/// The same for a dashboard that goes into a file of its own.
fn leaks_of(offline: &sheet_live::offline::Offline, tokens: &[String], root: &Path) -> Leaks {
    let mut search = Search::new(tokens, root);
    let files = &offline.files;
    offline.texts.iter().for_each(|(at, text)| search.look(&format!("`{at}`"), text));
    for (key, value) in &files.book {
        search
            .look_in(if key == "name" { "The workbook's name" } else { "A name for cells" }, value);
    }
    for sheet in files.sheets.values() {
        search.look("The name of a sheet", &sheet.name);
        for (at, line) in &sheet.cells {
            let place = || format!("`{}!{at}`", sheet.name);
            match &line.content {
                Content::Text(words) => {
                    search.look(&place(), words);
                    words.links().into_iter().for_each(|to| search.look(&place(), to));
                }
                Content::Formula(formula) => search.look(&place(), formula),
                _ => {}
            }
        }
    }
    for (path, part) in &files.parts {
        search.look_in(&format!("`{path}`"), part);
    }
    search.found
}

fn leaks(book: &sheet_export::Book, tokens: &[String], root: &Path) -> Leaks {
    let mut search = Search::new(tokens, root);
    let mut look = |place: &str, text: &str| search.look(place, text);
    look("The workbook's name", book.title.as_deref().unwrap_or(""));
    for name in &book.names {
        look("A name for cells", &name.name);
        look(&format!("The name `{}`", name.name), &name.refers_to);
    }
    for sheet in &book.sheets {
        for (at, cell) in &sheet.cells {
            let place = || format!("`{}!{at}`", sheet.name);
            if let CellValue::Text(text) = &cell.value {
                look(&place(), text);
            }
            if let Some(formula) = &cell.formula {
                look(&place(), formula);
            }
            // Of links on some words, one at most is in the file, and it is this one.
            if let Some(link) = &cell.link {
                look(&place(), link);
            }
            for own in &cell.comments {
                look(
                    &format!("A comment on {}", place()),
                    &format!("{}: {}", own.author, own.text),
                );
            }
        }
        look("The name of a sheet", &sheet.name);
        look(&format!("A table on `{}`", sheet.name), &words(&sheet.tables));
        look(&format!("A chart on `{}`", sheet.name), &words(&sheet.charts));
        look(&format!("A pivot on `{}`", sheet.name), &words(&sheet.pivots));
        look(&format!("A scenario on `{}`", sheet.name), &words(&sheet.scenarios));
        let rules = words(&(&sheet.validation, &sheet.conditional));
        look(&format!("A rule for cells of `{}`", sheet.name), &rules);
    }
    search.found
}

/// All the texts in `part`, as they were typed.
fn words(part: &impl std::fmt::Debug) -> String {
    let text = format!("{part:?}").replace("\\\\", "\u{1}");
    let text = ["\\n", "\\r", "\\t"].iter().fold(text, |text, code| text.replace(code, " "));
    text.replace('\u{1}', "\\")
}

/// What access keys start with, and the least number of characters that follow.
const KEYS: [(&str, usize); 19] = [
    ("ghp_", 30),
    ("gho_", 30),
    ("ghu_", 30),
    ("ghs_", 30),
    ("ghr_", 30),
    ("github_pat_", 30),
    ("glpat-", 20),
    ("sk-", 30),
    ("sk_live_", 20),
    ("rk_live_", 20),
    ("xoxa-", 20),
    ("xoxb-", 20),
    ("xoxp-", 20),
    ("xoxr-", 20),
    ("xoxs-", 20),
    ("AIza", 35),
    ("npm_", 36),
    ("AKIA", 16),
    ("ASIA", 16),
];

/// What in `text` opens something, or none.
fn secret(text: &str, tokens: &[String]) -> Option<&'static str> {
    if tokens.iter().any(|token| token.len() >= 8 && text.contains(token.as_str())) {
        return Some("the key of the canvas link");
    }
    if text.contains("-----BEGIN ") && text.contains("PRIVATE KEY") {
        return Some("a private key");
    }
    let key = KEYS.iter().any(|(start, least)| {
        text.match_indices(start).any(|(at, _)| {
            let rest = &text[at + start.len()..];
            let fits = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-');
            let run = &rest[..rest.find(|c| !fits(c)).unwrap_or(rest.len())];
            let is_key = match *start {
                "AKIA" | "ASIA" => {
                    let fits = |c: char| c.is_ascii_uppercase() || c.is_ascii_digit();
                    run.len() == *least && run.chars().all(fits)
                }
                // A web address can say `sk-` and then plain words.
                "sk-" | "npm_" => {
                    let has = |test: fn(&char) -> bool| run.chars().any(|c| test(&c));
                    run.len() >= *least
                        && has(char::is_ascii_digit)
                        && has(char::is_ascii_uppercase)
                        && has(char::is_ascii_lowercase)
                }
                _ => run.len() >= *least,
            };
            is_key && starts_word(text, at)
        })
    });
    key.then_some("something that looks like an access key")
}

fn starts_word(text: &str, at: usize) -> bool {
    text[..at].chars().next_back().is_none_or(|c| !c.is_ascii_alphanumeric())
}

/// Whether `text` names one of `folders`, or someone's home folder. A web address with a `/home/`
/// in it does not.
fn names_folder(text: &str, folders: &[String]) -> bool {
    let homes = ["/home/", "/Users/", "C:\\Users\\", "C:/Users/"];
    let begins = |part: &str| text.match_indices(part).any(|(at, _)| starts_word(text, at));
    homes.into_iter().any(begins)
        || folders.iter().any(|folder| {
            text.match_indices(folder.as_str()).any(|(at, _)| {
                let next = text[at + folder.len()..].chars().next();
                starts_word(text, at)
                    && next.is_none_or(|c| !(c.is_alphanumeric() || matches!(c, '_' | '-')))
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exports_go_to_build_under_the_path_of_the_workbook() {
        assert_eq!(out_path("plans/fleet.sheet"), Path::new("build/plans/fleet.xlsx"));
    }

    #[test]
    fn keys_are_found_and_words_that_look_a_little_like_them_are_not() {
        let tokens = ["canvas-token".to_string()];
        let long = "a1".repeat(18);
        for text in [
            "http://127.0.0.1:4000/?token=canvas-token".to_string(),
            format!("key: ghp_{long}"),
            "AKIAABCDEFGHIJKLMNOP.".to_string(),
            "-----BEGIN RSA PRIVATE KEY-----".to_string(),
            format!("sk-ant-{}", "aB3".repeat(12)),
            words(&vec![format!("From:\nghu_{long}")]),
        ] {
            assert!(secret(&text, &tokens).is_some(), "{text}");
        }
        for text in [
            "task-force",
            "risk-1",
            "AKIA",
            "https://shop.example/?token=9",
            "https://shop.example/sk-bratislava-region-quarterly-report-2027",
        ] {
            assert_eq!(secret(text, &tokens), None, "{text}");
        }
        assert_eq!(secret(&format!("risk-{long}"), &tokens), None);
    }

    #[test]
    fn a_name_that_is_a_key_is_found_and_not_repeated() {
        let key = format!("ghp_{}", "a1".repeat(18));
        let name = sheet_export::Name { name: key.clone(), refers_to: "=A1".into(), sheet: None };
        let note = Some(format!("Rates from {key}"));
        let scenario = sheet_export::Scenario { name: "Wet".into(), note, inputs: Vec::new() };
        let scenarios = vec![scenario];
        let sheet = sheet_export::Sheet { name: key.clone(), scenarios, ..Default::default() };
        let book =
            sheet_export::Book { names: vec![name], sheets: vec![sheet], ..Default::default() };
        let found = leaks(&book, &[], Path::new("/work")).secrets;
        assert_eq!(found.len(), 3, "{found:?}");
        assert!(!found.concat().contains(&key));
    }

    #[test]
    fn a_folder_that_was_there_is_left_alone_and_a_link_is_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let (root, other) = (dir.path().join("project"), dir.path().join("other"));
        std::fs::create_dir_all(root.join("build")).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        let git = git(&root).args(["init", "-q"]).status();
        assert!(git.unwrap().success());
        let file = out_path("plans/fleet.sheet");
        let said = write_out(&root, &file, b"x").unwrap();
        assert!(said.unwrap().contains("not to commit"));
        assert!(!root.join("build/.gitignore").exists());

        std::fs::remove_dir_all(root.join("build")).unwrap();
        assert_eq!(write_out(&root, &file, b"x").unwrap(), None);
        assert!(root.join("build/.gitignore").exists());

        std::fs::remove_dir_all(root.join("build")).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&other, root.join("build")).unwrap();
            assert!(write_out(&root, &file, b"x").is_err());
            assert_eq!(std::fs::read_dir(&other).unwrap().count(), 0);
        }
    }

    #[test]
    fn folders_of_this_computer_are_told_from_web_addresses() {
        let folders = ["/work/plans".to_string()];
        assert!(names_folder("from /work/plans/trips.csv", &folders));
        assert!(names_folder("C:\\Users\\sam\\trips.xlsx", &folders));
        assert!(!names_folder("/work/plans-2", &folders));
        assert!(!names_folder("https://shop.example/home/garden", &folders));
    }
}
