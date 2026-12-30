//! `publish_range`: the values of a range in `publish/<name>.json`, in the `sheet-range.v1` format that
//! other canvases read. The file changes only when what it says does.

use std::fmt::Write;
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;

use canvas_engine::docs::write_atomic;
use canvas_engine::tools::arg_str;
use canvas_engine::{Engine, ToolError, ToolOutput, ToolSpec, doc_key};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sheet_live::{publish, target};
use sheet_model::CellRange;
use sheet_model::book::is_id;
use sheet_model::files::PublishedRange;
use sheet_model::json::write_json;

use crate::tools::{book_path, path_schema};
use crate::{KIND, SheetModule, blocking};

pub const TOOLS: [&str; 1] = ["publish_range"];

/// The most cells with an error that an answer names.
const MOST: usize = 10;

pub fn specs() -> Vec<ToolSpec> {
    vec![ToolSpec::new(
        "publish_range",
        "Write the values of a range to `publish/<name>.json` in the workbook's folder, for other canvases and scripts that read numbers without a calculation engine: the columns with their types and number formats, the rows, and where they come from. Hidden rows and columns are left out. It is a copy that does not follow the workbook, so publish again under the same name when the numbers changed. A canvas that can show a part of a workbook live needs no file.",
        json!({
            "type": "object",
            "properties": {
                "path": path_schema(),
                "name": { "type": "string", "description": "What the file is called: lowercase letters, digits and hyphens, such as revenue-by-year. Publishing under a name that is there replaces it." },
                "range": { "type": "string", "description": "A range such as `Plan!A1:D8`, a name, a table or a sheet." },
                "title": { "type": ["string", "null"], "description": "What the numbers are, in a few words. Leaving it out keeps the one there is, and null takes it away." },
                "header": { "type": "boolean", "description": "Whether the first row names the columns. Left out, it does in a table and where its cells have the role header; otherwise the columns are called by their letters." },
                "csv": { "type": "boolean", "description": "Whether to keep the same as `publish/<name>.csv`. Left out, one that is there is kept up to date; false removes it." }
            },
            "required": ["path", "name", "range"],
        }),
    )]
}

impl SheetModule {
    pub(crate) async fn publish(
        &self,
        engine: &Arc<Engine>,
        args: &Value,
    ) -> Result<ToolOutput, ToolError> {
        let path = book_path(arg_str(args, "path")?)?;
        let name = arg_str(args, "name")?.to_string();
        if !is_id(&name) {
            return Err(ToolError::new(format!(
                "`{name}` cannot be the name of a file here. Use lowercase letters, digits and \
                 hyphens, such as revenue-by-year."
            )));
        }
        if sheet_model::book::kept_by_windows(&name) {
            return Err(ToolError::new(format!(
                "`{name}` cannot be the name of a file, since Windows keeps it for itself."
            )));
        }
        let text = arg_str(args, "range")?.to_string();
        let flag = |key: &str| match args.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Bool(flag)) => Ok(Some(*flag)),
            Some(_) => Err(ToolError::new(format!("`{key}` is true or false."))),
        };
        let (header, csv) = (flag("header")?, flag("csv")?);
        let title = match args.get("title") {
            None => None,
            Some(Value::Null) => Some(None),
            Some(Value::String(title)) => Some(Some(title.trim().to_string())),
            Some(_) => return Err(ToolError::new("`title` is a text.")),
        };

        let folder = self.root.join(&path);
        let (file, copy) = (format!("publish/{name}.json"), format!("publish/{name}.csv"));
        let (to, beside) = (folder.join(&file), folder.join(&copy));
        inside(&self.root, &to)?;
        let before = read(&to, &file)?;
        let title = title.unwrap_or_else(|| before.as_ref().and_then(|(_, old)| old.title.clone()));

        let ask = publish::Ask {
            name,
            title: title.filter(|title| !title.is_empty()),
            workbook: path.clone(),
            header,
        };
        let taken = self.on(engine, &path, move |session, _| {
            let at = target::resolve(session, &text).map_err(|why| ToolError::new(why.0))?;
            let made = publish::publish(session, &at, ask).map_err(|why| ToolError::new(why.0))?;
            let errors = made.errors.iter().take(MOST);
            let errors: Vec<String> =
                errors.map(|pos| session.address(&at.sheet, CellRange::cell(*pos))).collect();
            // A data file is elsewhere in the project, and may have changed since the commit.
            let linked = session.files().parts.keys().any(|part| part.starts_with("data/"));
            Ok((made, errors, linked, session.version().to_string()))
        });
        let (mut made, errors, linked, version) = taken.await?;
        // The commit says what is on disk, so what is open goes there first.
        let saved = engine.docs.flush(&doc_key(KIND, &path)).await.is_ok()
            && self.store.waiting(&path).is_empty();

        let out = blocking(move || {
            made.range.source.hash = hash(&made.range);
            if let Some((_, old)) = &before {
                keep_unknown(old, &mut made.range);
            }
            made.range.source.commit = (saved && !linked).then(|| commit(&folder)).flatten();
            let old = before.as_ref().map(|(text, _)| text.as_str());
            let is_same = before.as_ref().is_some_and(|(_, old)| {
                let mut old = old.clone();
                old.source.commit.clone_from(&made.range.source.commit);
                old == made.range
            });
            // The same numbers from another commit are no news to a reader, or to git.
            if !is_same {
                let value = serde_json::to_value(&made.range).map_err(anyhow::Error::from)?;
                write(&to, &file, &write_json(&value, old))?;
            }
            let keeps = csv.unwrap_or_else(|| beside.exists());
            if keeps {
                let text = publish::csv(&made.range);
                if std::fs::read_to_string(&beside).ok().as_ref() != Some(&text) {
                    write(&beside, &copy, &text)?;
                }
            } else if beside.exists() {
                std::fs::remove_file(&beside).map_err(|why| {
                    ToolError::new(format!("`{copy}` could not be removed: {why}"))
                })?;
            }

            let source = &made.range.source;
            let mut out = json!({
                "path": path,
                "file": format!("{path}/{file}"),
                "changed": !is_same,
                "range": source.range,
                "header": made.header,
                "columns": made.range.columns.iter().map(|c| &c.name).collect::<Vec<_>>(),
                "rows": made.range.rows.len(),
                "version": version,
            });
            if keeps {
                out["csv"] = format!("{path}/{copy}").into();
            }
            if let Some((_, old)) = before.filter(|(_, old)| old.source.range != source.range) {
                out["wasRange"] = old.source.range.into();
            }
            let mut notes = Vec::new();
            if !errors.is_empty() {
                let more = made.errors.len() - errors.len();
                let more = if more > 0 { format!(" and {more} more") } else { String::new() };
                notes.push(format!(
                    "Readers get an error in place of a value for {}{more}.",
                    errors.join(", ")
                ));
            }
            for (count, one, many) in
                [(made.hidden_rows, "row", "rows"), (made.hidden_columns, "column", "columns")]
            {
                match count {
                    0 => {}
                    1 => notes.push(format!("1 hidden {one} is left out.")),
                    _ => notes.push(format!("{count} hidden {many} are left out.")),
                }
            }
            for block in &made.cut {
                notes.push(format!(
                    "{block} shows only its first rows on the sheet, so not all of it is there."
                ));
            }
            if !notes.is_empty() {
                out["notes"] = notes.into();
            }
            Ok::<_, ToolError>(out)
        });
        Ok(ToolOutput::json(out.await??))
    }
}

/// Refuses a file that a link in the project leads out of it.
fn inside(root: &Path, to: &Path) -> Result<(), ToolError> {
    let there = to.ancestors().skip(1).find(|folder| folder.symlink_metadata().is_ok());
    let real = std::fs::canonicalize(there.unwrap_or(root)).ok();
    let root = std::fs::canonicalize(root).ok();
    match (real, root) {
        (Some(real), Some(root)) if real.starts_with(&root) => Ok(()),
        _ => Err(ToolError::new(
            "Nothing was published: the `publish` folder is a link that leads out of the project.",
        )),
    }
}

/// The published range that is there. One that this version cannot read is never written over.
fn read(to: &Path, file: &str) -> Result<Option<(String, PublishedRange)>, ToolError> {
    let text = match std::fs::read_to_string(to) {
        Ok(text) => text,
        Err(why) if why.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(why) => return Err(ToolError::new(format!("`{file}` cannot be read: {why}"))),
    };
    match serde_json::from_str(text.trim_start_matches('\u{feff}')) {
        Ok(range) => Ok(Some((text, range))),
        Err(why) => Err(ToolError::new(format!(
            "`{file}` is there and is not a published range that this version reads ({why}), so it \
             is left alone. Use another name, or remove it first."
        ))),
    }
}

/// Takes over what a newer version wrote and this one does not know.
fn keep_unknown(old: &PublishedRange, new: &mut PublishedRange) {
    new.other.clone_from(&old.other);
    new.source.other.clone_from(&old.source.other);
    for column in &mut new.columns {
        if let Some(same) = old.columns.iter().find(|own| own.name == column.name) {
            column.other.clone_from(&same.other);
        }
    }
}

fn write(to: &Path, file: &str, text: &str) -> Result<(), ToolError> {
    write_atomic(to, text.as_bytes())
        .map_err(|why| ToolError::new(format!("`{file}` could not be written: {why}")))
}

/// Of all that a reader shows.
fn hash(range: &PublishedRange) -> String {
    let shown = json!([range.title, range.columns, range.rows, range.formats]);
    let digest = Sha256::digest(shown.to_string());
    digest[..16].iter().fold("sha256-".to_string(), |mut out, byte| {
        let _ = write!(out, "{byte:02x}");
        out
    })
}

/// The commit that last changed the workbook, when nothing in it changed since. What was published
/// from it does not count.
fn commit(folder: &Path) -> Option<String> {
    let git = |args: &[&str]| {
        let mut git = crate::git(folder);
        git.args(args).args(["--", ".", ":(exclude)publish"]).stdout(Stdio::piped());
        let out = git.output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    let clean = git(&["status", "--porcelain", "--untracked-files=all"])?.is_empty();
    let last = clean.then(|| git(&["rev-list", "-1", "HEAD"]))??;
    let is_hash = last.len() >= 7 && last.bytes().all(|b| b.is_ascii_hexdigit());
    is_hash.then_some(last)
}
