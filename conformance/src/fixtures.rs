//! The workbooks on disk, and the differences from Excel that are already explained.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::workbook::{Result, Value};
use crate::{Outcome, Verdict, judge};

pub fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures")
}

/// Every workbook, as its path below `fixtures/` with forward slashes, in order.
pub fn list() -> Result<Vec<String>> {
    fn walk(dir: &Path, found: &mut Vec<String>) -> Result<()> {
        for entry in std::fs::read_dir(dir)? {
            let path = entry?.path();
            if path.is_dir() {
                walk(&path, found)?;
            } else if path.extension().is_some_and(|e| e == "xlsx") {
                let name = path.strip_prefix(root())?.to_str().ok_or("a name is not UTF-8")?;
                found.push(name.replace('\\', "/"));
            }
        }
        Ok(())
    }
    let mut found = Vec::new();
    walk(&root(), &mut found)?;
    found.sort();
    Ok(found)
}

/// Where a workbook came from, from `fixtures/index.tsv`.
pub struct Entry {
    pub sha256: String,
    /// The program, version and calculation engine that the file says saved it.
    pub program: String,
    pub version: String,
    pub calc_id: String,
}

pub fn index() -> Result<BTreeMap<String, Entry>> {
    let text = std::fs::read_to_string(root().join("index.tsv"))?;
    let lines = text.lines().filter(|line| !line.starts_with('#'));
    lines
        .map(|line| match line.split('\t').collect::<Vec<_>>()[..] {
            [name, sha256, program, version, calc_id] => {
                let [sha256, program, version, calc_id] =
                    [sha256, program, version, calc_id].map(String::from);
                Ok((name.to_string(), Entry { sha256, program, version, calc_id }))
            }
            _ => Err(format!("index.tsv: {line:?} does not have five fields").into()),
        })
        .collect()
}

pub fn sha256(path: &Path) -> Result<String> {
    let digest = Sha256::digest(std::fs::read(path)?);
    Ok(digest.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Why some cells differ from Excel, from `known.json`.
#[derive(Deserialize, Serialize)]
pub struct Cause {
    pub id: String,
    pub title: String,
    pub example: String,
    pub excel: String,
    pub engine: String,
    /// Workbook to the cells that differ, as `Sheet!A1`, each with what the engine gave.
    pub cells: BTreeMap<String, BTreeMap<String, String>>,
}

pub fn causes() -> Result<Vec<Cause>> {
    let text = std::fs::read_to_string(root().join("../known.json"))?;
    Ok(serde_json::from_str(&text)?)
}

/// Brings `known.json` up to date with a run: listed cells that now match Excel go, and the others get
/// the engine's present value. A cell that is not listed stays a surprise, since it needs a cause.
pub fn update(names: &[String], outcomes: &[Outcome], causes: &mut Vec<Cause>) -> Result<()> {
    let mut now = BTreeMap::new();
    for (name, outcome) in names.iter().zip(outcomes) {
        if let Some(failure) = &outcome.failure {
            return Err(format!("{name} could not be checked: {failure}").into());
        }
        for m in &outcome.mismatches {
            now.insert((name.as_str(), format!("{}!{}", m.sheet, m.cell)), &m.engine);
        }
    }
    for cause in causes.iter_mut() {
        for (file, cells) in &mut cause.cells {
            cells.retain(|cell, listed| {
                let Some(value) = now.get(&(file.as_str(), cell.clone())) else { return false };
                if !as_listed(listed, value) {
                    *listed = value.to_string();
                }
                true
            });
        }
        cause.cells.retain(|_, cells| !cells.is_empty());
    }
    causes.retain(|cause| !cause.cells.is_empty());
    let mut text = Vec::new();
    let indent = serde_json::ser::PrettyFormatter::with_indent(b" ");
    causes.serialize(&mut serde_json::Serializer::with_formatter(&mut text, indent))?;
    text.push(b'\n');
    Ok(std::fs::write(root().join("../known.json"), text)?)
}

/// Whether the engine still gives the value that was listed. Leftovers of sums that cancel out move
/// with the last bit of the platform's arithmetic, so numbers get the usual allowance and a little.
fn as_listed(listed: &str, value: &Value) -> bool {
    match (listed.parse::<f64>(), value) {
        (Ok(a), Value::Number(b)) => {
            (a - b).abs() <= 1e-14 || judge(&Value::Number(a), value) != Verdict::Different
        }
        _ => listed == value.to_string(),
    }
}

/// What changed against `known.json`, in words. Empty when the run is as expected.
pub fn surprises(names: &[String], outcomes: &[Outcome], causes: &[Cause]) -> Vec<String> {
    let mut known = BTreeMap::new();
    for cause in causes {
        for (file, cells) in &cause.cells {
            known.extend(cells.iter().map(|(cell, value)| ((file.as_str(), cell.clone()), value)));
        }
    }
    let mut found = Vec::new();
    for (name, outcome) in names.iter().zip(outcomes) {
        if let Some(failure) = &outcome.failure {
            found.push(format!("{name}: could not be checked: {failure}"));
        }
        for m in &outcome.mismatches {
            let cell = format!("{}!{}", m.sheet, m.cell);
            let (formula, excel, engine) = (&m.formula, &m.excel, &m.engine);
            let line = format!("{name} {cell}: ={formula} is {engine}, Excel has {excel}");
            match known.remove(&(name.as_str(), cell)) {
                None => found.push(line),
                Some(listed) if !as_listed(listed, engine) => {
                    found.push(format!("{line}, known.json lists {listed}"));
                }
                Some(_) => {}
            }
        }
    }
    let fixed = known.into_keys().map(|(name, cell)| {
        format!("{name} {cell}: now matches Excel, so take it out of known.json")
    });
    found.extend(fixed);
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_listed_value_that_changes_is_noticed() {
        assert!(as_listed("1948", &Value::Number(1948.0)));
        assert!(!as_listed("1948", &Value::Number(5.0)));
        assert!(as_listed("-0.0000000000000004", &Value::Number(1e-16)));
        assert!(as_listed("#VALUE!", &Value::Error("#VALUE!".into())));
        assert!(!as_listed("#VALUE!", &Value::Error("#NUM!".into())));
    }
}
