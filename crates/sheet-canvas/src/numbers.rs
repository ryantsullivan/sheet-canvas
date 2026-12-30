//! The tools that say where a number comes from and whether a workbook is sound: `explain`, `trace`,
//! `find` and `audit`. They only read, and every figure they give comes with its cell.

use std::collections::BTreeMap;

use canvas_engine::ToolSpec;
use canvas_engine::serde_json::{Value, json};
use sheet_kit::{RULES, Severity};
use sheet_live::{Refused, Session, explain, target};

use sheet_model::calc::{CellRef, RangeRef};
use sheet_model::{CellPos, CellRange, MAX_COLS, MAX_ROWS};
use sheet_trace::{Direction, Find, Finding, Model, Scope};

/// The steps, matches and findings an answer holds, when it is not told how many.
const USUAL: u64 = 50;
const MOST: u64 = 200;
/// How many more places of one finding are listed.
const PLACES: usize = 20;

/// The names of the tools here.
pub const TOOLS: [&str; 4] = ["explain", "trace", "find", "audit"];

pub fn specs() -> Vec<ToolSpec> {
    let path = json!({ "type": "string", "description": "The workbook's folder, such as `plans/fleet.sheet`." });
    let limit = json!({ "type": "integer", "minimum": 1, "maximum": MOST, "description": format!("The most to list. {USUAL} unless you say otherwise.") });
    vec![
        ToolSpec::new(
            "explain",
            "Say how one number is made: its formula with the values in it, the cells it reads, the inputs it rests on with their sources, the outputs it feeds, and where an error began. Use it before you state what drives a figure, and cite the addresses it returns.",
            json!({
                "type": "object",
                "properties": {
                    "path": path,
                    "cell": { "type": "string", "description": "One cell, such as `Plan!D8`, or a name that stands for one." },
                },
                "required": ["path", "cell"],
            }),
        )
        .read_only(),
        ToolSpec::new(
            "trace",
            "Follow the cells that feed a range, or the formulas that use it, step by step. Cells filled from one formula are one step. Use dependents before you change an input, to see what moves.",
            json!({
                "type": "object",
                "properties": {
                    "path": path,
                    "range": { "type": "string", "description": "A cell, a range, a name, a table or a sheet." },
                    "direction": { "type": "string", "enum": ["precedents", "dependents"], "description": "precedents: what it reads, back to the inputs. dependents: what reads it, on to the outputs." },
                    "depth": { "type": "integer", "minimum": 1, "maximum": 100, "description": "How many steps to go. 3 unless you say otherwise." },
                    "limit": limit,
                },
                "required": ["path", "range", "direction"],
            }),
        )
        .read_only(),
        ToolSpec::new(
            "find",
            "Find a number, a word, a function or a name anywhere in a workbook. `1200` also finds a cell that shows `$1,200`.",
            json!({
                "type": "object",
                "properties": {
                    "path": path,
                    "text": { "type": "string" },
                    "in": { "type": "array", "items": { "type": "string", "enum": ["values", "formulas", "names"] }, "description": "Where to look. Everywhere unless you say otherwise." },
                    "sheet": { "type": "string", "description": "Only on this sheet." },
                    "limit": limit,
                },
                "required": ["path", "text"],
            }),
        )
        .read_only(),
        ToolSpec::new(
            "audit",
            "Check a workbook for what makes numbers wrong or hard to trust: errors and failed checks, loops, numbers typed inside formulas, cells that break the pattern around them, and inputs that are unused, unnamed or without a source. The brand kit says how serious each rule is. Returns findings with addresses, the most serious first, and the rules that found nothing.",
            json!({
                "type": "object",
                "properties": {
                    "path": path,
                    "range": { "type": "string", "description": "Only findings here: a range, a name, a table or a sheet." },
                    "rules": { "type": "array", "items": { "type": "string", "enum": RULES }, "description": "Only these rules." },
                    "checklist": { "type": "boolean", "description": "Also return the brand kit's checklist for a reviewer: what to judge by eye." },
                    "limit": limit,
                },
                "required": ["path"],
            }),
        )
        .read_only(),
    ]
}

/// Answers one of the tools of [`specs`] from an open workbook.
pub fn call(name: &str, session: &Session, args: &Value) -> Result<Value, Refused> {
    let model = explain::model(session);
    let mut out = match name {
        "explain" => explain::cell(session, &model, required(args, "cell")?),
        "trace" => trace(session, &model, args),
        "find" => find(session, &model, args),
        "audit" => audit(session, &model, args),
        _ => Err(Refused(format!("There is no tool named `{name}`."))),
    }?;
    out["version"] = session.version().into();
    if let Some(problem) = session.calc_problem() {
        out["notCalculated"] = problem.into();
    }
    Ok(out)
}

fn trace(session: &Session, model: &Model, args: &Value) -> Result<Value, Refused> {
    let from = range(session, required(args, "range")?)?;
    let direction = match required(args, "direction")? {
        "precedents" => Direction::Precedents,
        "dependents" => Direction::Dependents,
        other => {
            return Err(Refused(format!(
                "`direction` is precedents or dependents, not `{other}`."
            )));
        }
    };
    let depth = whole(args, "depth", 3, 100)? as u32;
    let limit = whole(args, "limit", USUAL, MOST)? as usize;
    Ok(json!(sheet_trace::trace(model, from, direction, depth, limit)))
}

fn find(session: &Session, model: &Model, args: &Value) -> Result<Value, Refused> {
    let text = required(args, "text")?;
    let places = texts(args, "in", &["values", "formulas", "names"])?;
    let looks = |place| places.as_ref().is_none_or(|places| places.iter().any(|p| p == place));
    let sheet = match optional(args, "sheet")? {
        Some(name) => {
            let id = target::sheet(session, name)?;
            session.index(&id)
        }
        None => None,
    };
    let what = Find {
        text,
        values: looks("values"),
        formulas: looks("formulas"),
        names: looks("names"),
        sheet,
        limit: whole(args, "limit", USUAL, MOST)? as usize,
    };
    Ok(json!(sheet_trace::find(model, what)))
}

fn audit(session: &Session, model: &Model, args: &Value) -> Result<Value, Refused> {
    let range = optional(args, "range")?.map(|text| area(session, text)).transpose()?;
    let rules = texts(args, "rules", &RULES)?;
    let limit = whole(args, "limit", USUAL, MOST)? as usize;
    let findings = sheet_trace::audit(model, Scope { range, rules: rules.as_deref() });
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    findings.iter().for_each(|finding| *counts.entry(finding.rule).or_default() += 1);
    let is_off = |rule: &str| model.kit.rules.get(rule) == Some(&Severity::Off);
    let ran = |rule: &&str| rules.as_ref().is_none_or(|only| only.iter().any(|r| r == rule));
    let (off, on): (Vec<&str>, Vec<&str>) = RULES.into_iter().filter(ran).partition(|r| is_off(r));
    let clean: Vec<&str> = on.into_iter().filter(|rule| !counts.contains_key(rule)).collect();
    let more = findings.len().saturating_sub(limit);
    let listed = findings.iter().take(limit).map(|finding| describe(session, finding));
    let mut out =
        json!({ "findings": listed.collect::<Vec<_>>(), "counts": counts, "clean": clean });
    if more > 0 {
        out["moreFindings"] = more.into();
    }
    if !off.is_empty() {
        out["off"] = json!(off);
    }
    Ok(out)
}

pub(crate) fn describe(session: &Session, finding: &Finding) -> Value {
    let mut out = json!(finding);
    let more = finding.also.len().saturating_sub(PLACES);
    if more > 0 {
        out["also"] = json!(finding.also[..PLACES]);
        out["moreAlso"] = more.into();
    }
    if finding.rule == "formula-error" {
        let RangeRef { sheet, range } = finding.ranges[0];
        if let Some(why) = session.failed().get(&CellRef { sheet, cell: range.start }) {
            out["detail"] = why.as_str().into();
        }
    }
    out
}

/// What a text of the arguments means, by the place of its sheet.
fn range(session: &Session, text: &str) -> Result<RangeRef, Refused> {
    let at = target::resolve(session, text)?;
    let sheet = session.index(&at.sheet).ok_or_else(|| {
        Refused(format!("The sheet of `{text}` is not in this workbook any more."))
    })?;
    Ok(RangeRef { sheet, range: at.range })
}

/// The same, with all of a sheet when the text names one. Charts and what arrays fill can lie outside
/// the cells that someone typed.
fn area(session: &Session, text: &str) -> Result<RangeRef, Refused> {
    let mut at = range(session, text)?;
    let first = CellPos::new(1, 1);
    let sheet = target::sheet(session, text.trim().trim_end_matches('!')).ok();
    if at.range.start == first && sheet.is_some_and(|id| session.index(&id) == Some(at.sheet)) {
        at.range = CellRange::new(first, CellPos::new(MAX_ROWS, MAX_COLS));
    }
    Ok(at)
}

fn optional<'a>(args: &'a Value, key: &str) -> Result<Option<&'a str>, Refused> {
    match &args[key] {
        Value::Null => Ok(None),
        Value::String(text) if !text.trim().is_empty() => Ok(Some(text)),
        _ => Err(Refused(format!("`{key}` has to be a text that is not empty."))),
    }
}

fn required<'a>(args: &'a Value, key: &str) -> Result<&'a str, Refused> {
    optional(args, key)?.ok_or_else(|| Refused(format!("`{key}` is missing.")))
}

fn whole(args: &Value, key: &str, usual: u64, most: u64) -> Result<u64, Refused> {
    match &args[key] {
        Value::Null => Ok(usual),
        value => value.as_u64().filter(|n| (1..=most).contains(n)).ok_or_else(|| {
            Refused(format!("`{key}` has to be a whole number from 1 to {most}, not {value}."))
        }),
    }
}

/// A list of words that are each one of `known`.
fn texts(args: &Value, key: &str, known: &[&str]) -> Result<Option<Vec<String>>, Refused> {
    let list = match &args[key] {
        Value::Null => return Ok(None),
        Value::Array(list) => list,
        _ => return Err(Refused(format!("`{key}` has to be a list."))),
    };
    let word = |item: &Value| match item.as_str() {
        Some(text) if known.contains(&text) => Ok(text.to_string()),
        _ => Err(Refused(format!("`{key}` holds {item}, and knows {}.", known.join(", ")))),
    };
    let list: Vec<String> = list.iter().map(word).collect::<Result<_, _>>()?;
    Ok((!list.is_empty()).then_some(list))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use canvas_engine::yrs::{Doc, Transact};
    use sheet_kit::SheetKit;
    use sheet_live::{Files, Wire, wire};
    use sheet_model::cells::SheetCells;

    use super::*;

    /// The example workbook, open and calculated.
    fn example() -> Session {
        let root = Path::new("../../examples/bike-share.sheet");
        let read = |path: &Path| std::fs::read_to_string(path).unwrap();
        let object = |text: String| match serde_json::from_str(&text).unwrap() {
            Value::Object(object) => object,
            _ => panic!("a file holds an object"),
        };
        let mut files =
            Files { book: object(read(&root.join("workbook.json"))), ..Files::default() };
        for entry in std::fs::read_dir(root.join("sheets")).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|e| e == "cells") {
                let id = path.file_stem().unwrap().to_str().unwrap().to_string();
                files.sheets.insert(id, SheetCells::read(&read(&path)).0);
            }
        }
        for part in ["charts/revenue-and-cost.json", "tables/stations.json", "comments/t-7k2m.json"]
        {
            files.parts.insert(part.into(), Value::Object(object(read(&root.join(part)))));
        }
        let doc = Doc::new();
        wire::write(&mut doc.transact_mut(), &Wire::changes(&Wire::default(), &files.wire()));
        let engine = Box::new(sheet_calc::Engine::new());
        let mut session = Session::new("t", SheetKit::neutral(), engine);
        session.sync(&doc);
        session
    }

    #[test]
    fn a_number_is_explained_from_the_open_workbook() {
        let session = example();
        let out = call("explain", &session, &json!({ "cell": "TotalProfit" })).unwrap();
        assert_eq!(out["cell"]["address"], "Summary!B2");
        assert_eq!(out["cell"]["name"], "TotalProfit");
        let inputs = out["inputs"].as_array().unwrap();
        let fare = inputs.iter().find(|input| input["name"] == "RevenuePerRide").unwrap();
        assert_eq!(
            (&fare["address"], &fare["source"]),
            (&json!("Inputs!B5"), &json!("Fare table"))
        );
        assert!(out["version"].is_string());
        let refused = call("explain", &session, &json!({ "cell": "Stations" })).unwrap_err();
        assert!(refused.0.contains("explain takes one cell"), "{refused}");
    }

    #[test]
    fn an_input_is_traced_on_to_the_outputs() {
        let session = example();
        let args = json!({ "range": "RevenuePerRide", "direction": "dependents", "depth": 10 });
        let out = call("trace", &session, &args).unwrap();
        let steps = out["steps"].as_array().unwrap();
        assert!(steps.iter().any(|step| step["address"] == "Summary!B2"), "{steps:?}");
        assert_eq!(out["more"], false);
        for (key, value) in
            [("direction", json!("up")), ("depth", json!(0)), ("range", json!("Nowhere"))]
        {
            let mut args = args.clone();
            args[key] = value;
            assert!(call("trace", &session, &args).is_err(), "{key}");
        }
    }

    #[test]
    fn a_search_can_be_narrowed() {
        let session = example();
        let all = call("find", &session, &json!({ "text": "2.4" })).unwrap();
        assert_eq!(all["matches"][0]["address"], "Inputs!B5");
        let args = json!({ "text": "2.4", "sheet": "Plan", "in": ["values"] });
        assert_eq!(call("find", &session, &args).unwrap()["total"], 0);
        assert!(call("find", &session, &json!({ "text": "2.4", "in": ["cells"] })).is_err());
    }

    #[test]
    fn an_audit_says_what_was_found_and_what_was_clean() {
        let session = example();
        let out = call("audit", &session, &json!({})).unwrap();
        assert_eq!(out["findings"][0]["severity"], "warning");
        assert_eq!(out["counts"]["hard-coded-number"], 1);
        assert!(out["clean"].as_array().unwrap().contains(&json!("circular-reference")));
        let args = json!({ "rules": ["hard-coded-number"], "range": "Inputs" });
        let out = call("audit", &session, &args).unwrap();
        assert_eq!(out["findings"], json!([]));
        assert_eq!(out["clean"], json!(["hard-coded-number"]));
        let all = area(&session, "Plan").unwrap().range;
        assert_eq!((all.end.row, all.end.col), (MAX_ROWS, MAX_COLS));
        assert_eq!(area(&session, "Plan!A1:B2").unwrap().range.end, CellPos::new(2, 2));
        let one = call("audit", &session, &json!({ "limit": 1 })).unwrap();
        assert_eq!(one["findings"].as_array().unwrap().len(), 1);
        assert!(one["moreFindings"].as_u64().unwrap() > 0);
    }
}
