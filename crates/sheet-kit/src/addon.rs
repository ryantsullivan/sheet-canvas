//! A kit's sheet add-on: `sheet.json` in the folder `kit.json` names under `canvases.sheet`. The
//! format is in `docs/KITS.md` and `schemas/kit-sheet.schema.json`.
//!
//! Reading is forgiving. A part that is wrong is left out and reported as a sentence, and the kit's
//! derived styles stand in for it, so a slip in one role never costs a workbook its look.

use std::collections::BTreeMap;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sheet_model::style::{CellStyle, Color, Role};

/// The font of every cell.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct FontPart {
    pub family: Option<String>,
    pub excel: Option<String>,
    pub size: Option<f64>,
    pub files: Option<Vec<String>>,
}

/// How a chart's title is written.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TitleStyle {
    pub bold: bool,
    /// In points.
    pub size: f64,
    pub color: Color,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Legend {
    None,
    Top,
    Right,
    Bottom,
}

/// How serious a finding is. `off` means the kit does not want the rule run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Off,
    Note,
    Warning,
    Error,
}

/// The rules audit knows, by the names a kit uses in `rules`.
pub const RULES: [&str; 15] = [
    "circular-reference",
    "failed-check",
    "formula-error",
    "broken-pattern",
    "short-total",
    "hard-coded-number",
    "empty-reference",
    "text-reference",
    "mixed-units",
    "input-not-styled",
    "input-without-source",
    "unused-input",
    "unnamed-input",
    "direct-formatting",
    "too-many-series",
];

/// What `sheet.json` says, with everything it leaves out as `None`.
#[derive(Clone, Debug, Default)]
pub(crate) struct Addon {
    pub font: FontPart,
    pub roles: BTreeMap<Role, CellStyle>,
    pub failed_check: Option<CellStyle>,
    pub formats: BTreeMap<String, String>,
    /// Checked field by field over the defaults in `kit.rs`.
    pub charts: Map<String, Value>,
    pub rules: BTreeMap<String, Severity>,
    pub template: Option<String>,
    pub reviewer: Option<String>,
}

fn part<T: DeserializeOwned>(value: Value, field: &str, problems: &mut Vec<String>) -> Option<T> {
    serde_json::from_value(value)
        .map_err(|error| problems.push(format!("sheet.json: {field} was left out: {error}.")))
        .ok()
}

/// A style, with the fields it should not have named.
fn style(value: Value, field: &str, problems: &mut Vec<String>) -> Option<CellStyle> {
    let style: CellStyle = part(value, field, problems)?;
    for key in style.unknown() {
        problems.push(format!("sheet.json: {field}.{key} is not a field this canvas knows."));
    }
    Some(style)
}

/// A path to a file of the add-on: relative, inside its folder, and not hidden.
fn path(value: Value, field: &str, extension: &str, problems: &mut Vec<String>) -> Option<String> {
    let text = value.as_str().unwrap_or_default();
    let text = text.strip_prefix("./").unwrap_or(text);
    let inside = !text.contains(['\\', ':'])
        && text.split('/').all(|part| !part.is_empty() && !part.starts_with('.'));
    if inside && text.to_lowercase().ends_with(extension) {
        return Some(text.to_string());
    }
    problems.push(format!(
        "sheet.json: {field} must be a {extension} file inside the sheet folder, with a path relative to sheet.json."
    ));
    None
}

/// Font sizes in points, as Excel allows them.
pub(crate) fn size(value: &Value) -> Option<f64> {
    value.as_f64().filter(|size| (1.0..=409.0).contains(size))
}

fn font(fields: Map<String, Value>, problems: &mut Vec<String>) -> FontPart {
    let mut font = FontPart::default();
    let name = |value: &Value| {
        value.as_str().map(str::trim).filter(|name| !name.is_empty()).map(str::to_string)
    };
    for (key, value) in fields {
        let ok = match key.as_str() {
            "family" => name(&value).map(|name| font.family = Some(name)),
            "excel" => name(&value).map(|name| font.excel = Some(name)),
            "size" => size(&value).map(|size| font.size = Some(size)),
            "files" => match value {
                Value::Array(files) => {
                    let files = files.into_iter();
                    let files = files.filter_map(|file| path(file, "font.files", ".ttf", problems));
                    font.files = Some(files.collect());
                    Some(())
                }
                _ => None,
            },
            _ => {
                problems.push(format!("sheet.json: font.{key} is not a field this canvas knows."));
                continue;
            }
        };
        if ok.is_none() {
            problems.push(format!("sheet.json: font.{key} has a value that cannot be used."));
        }
    }
    font
}

/// A name that can follow `fmt:` in a cell file.
fn is_format_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_lowercase())
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn object(value: Value, field: &str, problems: &mut Vec<String>) -> Map<String, Value> {
    match value {
        Value::Object(map) => map,
        _ => {
            problems.push(format!("sheet.json: {field} must be an object."));
            Map::new()
        }
    }
}

impl Addon {
    pub fn read(json: &str, problems: &mut Vec<String>) -> Option<Addon> {
        let Ok(Value::Object(fields)) = serde_json::from_str(json) else {
            problems.push("sheet.json is not a JSON object.".into());
            return None;
        };
        if fields.get("version").and_then(Value::as_u64) != Some(1) {
            problems.push(
                "sheet.json has a version this canvas does not read. It reads version 1; updating the canvas plugin may help."
                    .into(),
            );
            return None;
        }
        let mut addon = Addon::default();
        for (key, value) in fields {
            match key.as_str() {
                "version" | "$schema" => {}
                "font" => addon.font = font(object(value, "font", problems), problems),
                "roles" => {
                    for (name, look) in object(value, "roles", problems) {
                        let field = format!("roles.{name}");
                        let Ok(role) = name.parse::<Role>() else {
                            problems.push(format!("sheet.json: {field} is not a style role."));
                            continue;
                        };
                        if let Some(style) = style(look, &field, problems) {
                            addon.roles.insert(role, style);
                        }
                    }
                }
                "failedCheck" => addon.failed_check = style(value, "failedCheck", problems),
                "formats" => {
                    for (name, code) in object(value, "formats", problems) {
                        if !is_format_name(&name) {
                            problems.push(format!(
                                "sheet.json: formats.{name} needs a name of lowercase letters, digits and hyphens, starting with a letter."
                            ));
                            continue;
                        }
                        match code.as_str().filter(|code| !code.trim().is_empty()) {
                            Some(code) => drop(addon.formats.insert(name, code.to_string())),
                            None => problems.push(format!(
                                "sheet.json: formats.{name} must be an Excel number format code."
                            )),
                        }
                    }
                }
                "charts" => addon.charts = object(value, "charts", problems),
                "rules" => {
                    for (name, severity) in object(value, "rules", problems) {
                        let field = format!("rules.{name}");
                        if !RULES.contains(&name.as_str()) {
                            problems
                                .push(format!("sheet.json: {field} is not a rule audit knows."));
                        } else if let Some(severity) = part(severity, &field, problems) {
                            addon.rules.insert(name, severity);
                        }
                    }
                }
                "template" => addon.template = path(value, "template", ".xlsx", problems),
                "reviewer" => addon.reviewer = path(value, "reviewer", ".md", problems),
                other => {
                    problems.push(format!("sheet.json: {other} is not a field this canvas knows."))
                }
            }
        }
        Some(addon)
    }
}
