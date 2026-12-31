//! Results that are also saved as a file for people, such as a workbook.
//!
//! The file belongs to them once it is there. It is never taken away, and one that is not what the last run wrote is
//! moved aside under a free name before a new one takes its place.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use step_plan::Plan;

use crate::blame::{self, StepError};
use crate::duck::{Options, Session};
use crate::query::{name, text};
use crate::results::{Kind, kept_by_windows, kind};
use crate::run::{Set, disk};
use crate::store::{Made, read_print};
use crate::workbook;

/// A file that a run saved, or found as it had saved it before.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Saved {
    pub step: String,
    /// The path with its settings filled in.
    pub file: String,
    /// What stood there was not what the last run wrote. It is here now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub moved: Option<String>,
}

/// What a run wrote to a file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Wrote {
    /// The print of the rows.
    pub id: String,
    /// The print of the file.
    pub print: String,
}

/// How many rows fit in a sheet, below the names of the columns.
const SHEET: u64 = 1_048_575;
/// How many characters fit in a cell.
const CELL: u32 = 32_767;

/// Put the values of settings into a path such as `reports/net-{month}.xlsx`.
fn filled(path: &str, set: &[Set]) -> Result<String, String> {
    let (mut whole, mut rest) = (String::new(), path);
    while let Some(start) = rest.find('{') {
        let Some(end) = rest[start..].find('}').map(|end| start + end) else { break };
        let named = &rest[start + 1..end];
        let found = set.iter().find(|s| s.name.to_lowercase() == named.trim().to_lowercase());
        let Some(found) = found else {
            return Err(format!("There is no setting {named} for the file name {path}."));
        };
        let value = found.value.as_deref().unwrap_or_default().trim();
        if value.is_empty() || value.contains(['/', '\\']) {
            return Err(format!(
                "The value of {named} cannot be a part of the file name {path}: \"{value}\"."
            ));
        }
        whole.push_str(&rest[..start]);
        whole.push_str(value);
        rest = &rest[end + 1..];
    }
    whole.push_str(rest);
    Ok(whole)
}

/// Why nothing can be saved at `path`. The same on every system, so that a plan works on all of them.
fn problem(path: &str, options: &Options) -> Option<String> {
    let format = Path::new(path).extension().map(|e| e.to_string_lossy().to_lowercase());
    match format.as_deref() {
        Some("csv" | "parquet") => {}
        Some("xlsx") if options.duckdb.excel.is_some() => {}
        Some("xlsx") => return Some("DuckDB's part for Excel files is not here.".into()),
        _ => return Some(format!("{path} has to end in .xlsx, .csv or .parquet.")),
    }
    let out = format!("{path} leads out of the project folder.");
    if path.split('/').any(|part| part == "..") {
        return Some(out);
    }
    for part in path.split('/') {
        let odd = |c: char| r#"<>:"|?*\"#.contains(c) || c.is_control();
        let stem = part.split('.').next().unwrap_or_default().trim_end().to_lowercase();
        if part.is_empty() || part.ends_with(['.', ' ']) || part.contains(odd) || part.len() > 200 {
            return Some(format!("{path} is not a path that every computer takes."));
        }
        if kept_by_windows(&stem) {
            return Some(format!("Windows takes no file or folder called {stem}."));
        }
    }
    let whole = options.files.join(path);
    let there = whole.ancestors().skip(1).find_map(|above| fs::canonicalize(above).ok());
    let root = fs::canonicalize(&options.files).ok();
    if there.zip(root).is_none_or(|(there, root)| !there.starts_with(root)) {
        return Some(out);
    }
    let own = [&options.store, &options.results];
    if own.iter().any(|own| **own != options.files && whole.starts_with(own)) {
        return Some(format!("{path} is in a folder that is kept for the program."));
    }
    None
}

/// Where each step of `plan` saves its rows, by its name in lower case, and what is in the way.
pub(crate) fn paths(
    plan: &Plan,
    set: &[Set],
    options: &Options,
) -> (HashMap<String, String>, Vec<StepError>) {
    let (mut paths, mut wrong) = (HashMap::new(), Vec::new());
    let mut taken: Vec<(String, &str)> = Vec::new();
    let reads: Vec<String> =
        plan.steps.iter().flat_map(|s| &s.reads).map(|read| plain(read)).collect();
    for step in plan.steps.iter().filter(|s| s.result) {
        let Some(save) = &step.save else { continue };
        let path = filled(save, set).and_then(|path| match problem(&path, options) {
            Some(why) => Err(why),
            None if reads.contains(&plain(&path)) => Err(over(&path)),
            None => Ok(path),
        });
        match path {
            Err(why) => wrong.push(StepError::new(&step.name, why)),
            Ok(path) => {
                let key = plain(&path);
                if let Some((_, other)) = taken.iter().find(|(known, _)| *known == key) {
                    for (one, other) in [(*other, step.name.as_str()), (&step.name, *other)] {
                        let why = format!("{other} is saved as {path} too.");
                        wrong.push(StepError::new(one, why));
                    }
                }
                taken.push((key, &step.name));
                paths.insert(step.name.to_lowercase(), path);
            }
        }
    }
    (paths, wrong)
}

/// A path to compare, since some systems take capitals for the same.
fn plain(path: &str) -> String {
    path.replace('\\', "/").trim_start_matches("./").to_lowercase()
}

fn over(path: &str) -> String {
    format!("{path} is a file that a step reads, so nothing can be saved there.")
}

/// Only a run shows every file that was read.
pub(crate) fn not_read(
    step: &str,
    path: &str,
    made: &HashMap<String, Made>,
) -> Result<(), StepError> {
    let key = plain(path);
    let mut inputs = made.values().flat_map(|m| &m.inputs);
    match inputs.any(|input| plain(&input.path) == key) {
        true => Err(StepError::new(step, over(path))),
        false => Ok(()),
    }
}

/// Write the rows in `from` to `to`, in the format of its ending.
pub(crate) fn write(
    session: &mut Session,
    step: &str,
    made: &Made,
    from: &str,
    to: &Path,
) -> Result<(), StepError> {
    let said = |said| blame::read(step, "", &said, 0);
    let format = to.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    let excel = format == "xlsx";
    if excel && made.count > SHEET {
        let message = format!(
            "A sheet of Excel takes {SHEET} rows below the names of the columns, and this has {}. Save it as .csv.",
            made.count
        );
        return Err(StepError::new(step, message));
    }
    // What a cell cannot hold as it is.
    let mut odd = vec![false; made.columns.len()];
    let mut looks = Vec::new();
    if excel && !odd.is_empty() {
        let asks = made.columns.iter().enumerate().map(|(n, column)| {
            let quoted = name(&column.name);
            let odd = match kind(&column.kind) {
                Kind::Whole => format!("max(abs({quoted}::double)) >= 1e15"),
                Kind::Date | Kind::DateTime => format!("min({quoted}::timestamp) < '1900-03-01'"),
                Kind::Text | Kind::Other => format!("max(length({quoted}::varchar)) > {CELL}"),
                _ => "false".into(),
            };
            format!(
                "coalesce({odd}, false) as c{n}, \
                 coalesce(max(length({quoted}::varchar)), 0) as l{n}"
            )
        });
        let asks: Vec<String> = asks.collect();
        let row = session.ask(&format!("select {} from {from}", asks.join(", "))).map_err(said)?;
        for (n, odd) in odd.iter_mut().enumerate() {
            *odd = row.first().is_some_and(|row| row[format!("c{n}")] == true);
            let longest = row.first().and_then(|row| row[format!("l{n}")].as_u64());
            looks.push(workbook::Look::of(&made.columns[n], longest.unwrap_or_default(), *odd));
        }
    }
    let mut columns = Vec::new();
    for (column, odd) in made.columns.iter().zip(odd) {
        let quoted = name(&column.name);
        let kind = kind(&column.kind);
        if odd && matches!(kind, Kind::Text | Kind::Other) {
            let message = format!(
                "{} has a text of more than {CELL} characters, which is the most that a cell of Excel takes.",
                column.name
            );
            let column = Some(column.name.clone());
            return Err(StepError { column, ..StepError::new(step, message) });
        }
        columns.push(match (column.kind.as_str(), kind) {
            _ if odd => format!("{quoted}::varchar as {quoted}"),
            ("HUGEINT", _) => format!("{quoted}::bigint as {quoted}"),
            ("UHUGEINT", _) => format!("{quoted}::ubigint as {quoted}"),
            // Excel has times of day.
            ("TIME", _) if excel => quoted,
            (_, Kind::Other) => format!("{quoted}::varchar as {quoted}"),
            (_, Kind::Number) if excel => {
                format!("case when isfinite({quoted}) then {quoted} end as {quoted}")
            }
            _ => quoted,
        });
    }
    let options = match format.as_str() {
        "xlsx" => "format xlsx, header true",
        "csv" => "format csv, header",
        _ => "format parquet, compression zstd",
    };
    let path = text(&to.to_string_lossy());
    let copy = format!("copy (select {} from {from}) to {path} ({options})", columns.join(", "));
    session.ask(&copy).map_err(said)?;
    if excel {
        workbook::dress(to, &looks).map_err(|err| disk(step, &err))?;
    }
    Ok(())
}

/// Whether the file at `path` holds what a run wrote.
pub(crate) fn untouched(path: &Path, wrote: Option<&Wrote>) -> bool {
    wrote.is_some_and(|wrote| read_print(path).is_ok_and(|print| print == wrote.print))
}

/// A name beside `path` that no file has, such as `net (2).xlsx`.
pub(crate) fn beside(files: &Path, path: &str) -> io::Result<String> {
    let (start, end) = path.rsplit_once('.').unwrap_or((path, ""));
    let mut names = (2..10_000).map(|n| format!("{start} ({n}).{end}"));
    // Also a link that leads nowhere is there.
    names
        .find(|name| fs::symlink_metadata(files.join(name)).is_err())
        .ok_or_else(|| io::Error::other(format!("There are too many files like {path}.")))
}

pub(crate) fn there(files: &Path, path: &str) -> Option<PathBuf> {
    let whole = files.join(path);
    fs::symlink_metadata(&whole).is_ok().then_some(whole)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_in_settings() {
        let set = |value: Option<&str>| [Set::of("Month", value)];
        let path = "reports/net-{month}.xlsx";
        assert_eq!(filled(path, &set(Some("2026-10"))).unwrap(), "reports/net-2026-10.xlsx");
        for value in [None, Some(""), Some("../up"), Some("a\\b")] {
            assert!(filled(path, &set(value)).is_err(), "{value:?}");
        }
        assert!(filled("{year}.csv", &set(Some("1"))).is_err());
    }
}
