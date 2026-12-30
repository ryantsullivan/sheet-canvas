//! Writes REPORT.md from a run, so that its numbers are never typed by hand.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

use crate::fixtures::Cause;
use crate::workbook::{Result, Value};
use crate::{Outcome, arrays, blanks, computed, engine, functions};

const SOURCES: [(&str, &str); 4] = [
    ("ironcalc/", "IronCalc's own test workbooks"),
    ("poi/", "Apache POI test workbooks"),
    ("poi-from-xls/", "Apache POI `.xls` workbooks, converted"),
    ("own/", "Our own workbook, for what the others leave out"),
];

/// The cause in `known.json` for functions that the Excel used could not calculate.
const NO_EVIDENCE: &str = "excel-for-android";

/// The cause in `known.json` for formulas that the plugin's workbooks cannot hold.
const SUITE_LIMIT: &str = "old-arrays";

pub fn render(names: &[String], outcomes: &[Outcome], causes: &[Cause]) -> Result<String> {
    let mut out = String::new();
    let intro = include_str!("report-intro.md");
    writeln!(out, "{}", intro.trim_end())?;

    writeln!(out, "\n## Cells compared\n")?;
    writeln!(out, "| Source | Workbooks | Formula cells | Same | Close | Different |")?;
    writeln!(out, "| --- | ---: | ---: | ---: | ---: | ---: |")?;
    for (prefix, label) in SOURCES.into_iter().chain([("", "All")]) {
        let of_source = || {
            let pairs = names.iter().zip(outcomes);
            pairs.filter(move |(name, _)| name.starts_with(prefix)).map(|(_, o)| o)
        };
        let compared: usize = of_source().map(|o| o.compared).sum();
        let close: usize = of_source().map(|o| o.close).sum();
        let different: usize = of_source().map(|o| o.mismatches.len()).sum();
        let (files, same) = (of_source().count(), compared - close - different);
        writeln!(out, "| {label} | {files} | {compared} | {same} | {close} | {different} |")?;
    }
    let skipped: usize = outcomes.iter().map(|o| o.skipped).sum();
    writeln!(
        out,
        "\nSame means equal to 11 digits, and close means equal to at least 7. Another {skipped} cells \
         use random numbers and are left out."
    )?;

    coverage(&mut out, names, outcomes, causes)?;
    blank_table(&mut out)?;
    array_table(&mut out)?;
    computed_table(&mut out)?;
    differences(&mut out, names, outcomes, causes)?;
    Ok(out)
}

fn coverage(
    out: &mut String,
    names: &[String],
    outcomes: &[Outcome],
    causes: &[Cause],
) -> Result<()> {
    let all = functions::all();
    let missing = engine::unsupported(all.iter().map(|f| f.name))?;
    let mut used: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    for (name, (cells, wrong)) in outcomes.iter().flat_map(|o| &o.functions) {
        let entry = used.entry(name).or_default();
        *entry = (entry.0 + cells, entry.1 + wrong);
    }
    // Where Excel itself could not calculate a function, its value checks nothing.
    let no_evidence = causes.iter().find(|c| c.id == NO_EVIDENCE).ok_or("a cause is missing")?;
    for (name, outcome) in names.iter().zip(outcomes) {
        let Some(cells) = no_evidence.cells.get(name) else { continue };
        for m in &outcome.mismatches {
            if cells.contains_key(&format!("{}!{}", m.sheet, m.cell)) {
                for function in functions::used(&m.formula) {
                    if let Some(count) = used.get_mut(function.as_str()) {
                        *count = (count.0 - 1, count.1 - 1);
                    }
                }
            }
        }
    }
    used.retain(|_, count| count.0 > 0);
    writeln!(out, "\n## Function coverage\n")?;
    writeln!(
        out,
        "Excel has {} worksheet functions. The engine calculates {} of them. Checked means that at least one \
         workbook here uses the function.\n",
        all.len(),
        all.len() - missing.len()
    )?;
    writeln!(out, "| Group | In Excel | In the engine | Checked | Not calculated |")?;
    writeln!(out, "| --- | ---: | ---: | ---: | --- |")?;
    let mut groups: Vec<&str> = Vec::new();
    for f in &all {
        if groups.last() != Some(&f.group) {
            groups.push(f.group);
        }
    }
    for group in groups {
        let members: Vec<_> = all.iter().filter(|f| f.group == group).collect();
        let absent: Vec<_> =
            members.iter().map(|f| f.name).filter(|name| missing.contains(name)).collect();
        let checked = members
            .iter()
            .filter(|f| used.contains_key(f.name) && !missing.contains(f.name))
            .count();
        writeln!(
            out,
            "| {group} | {} | {} | {checked} | {} |",
            members.len(),
            members.len() - absent.len(),
            absent.join(", ")
        )?;
    }
    let unchecked: Vec<_> = all
        .iter()
        .filter(|f| f.in_scope && !missing.contains(f.name) && !used.contains_key(f.name))
        .map(|f| f.name)
        .collect();
    writeln!(
        out,
        "\nIn the plan's scope and in the engine, but in no workbook here, so not yet checked against \
         Excel ({}): {}.",
        unchecked.len(),
        unchecked.join(", ")
    )?;
    Ok(())
}

fn list(names: &BTreeSet<String>) -> String {
    if names.is_empty() {
        return "none".to_string();
    }
    names.iter().cloned().collect::<Vec<_>>().join(", ")
}

fn blank_table(out: &mut String) -> Result<()> {
    let cases = blanks::all()?;
    let mut changed = BTreeSet::new();
    for case in &cases {
        if case.observe()? == "changes" {
            changed.insert(format!("`={}`", case.example()));
        }
    }
    writeln!(out, "\n## Blank cells below the data\n")?;
    writeln!(
        out,
        "These formulas give the same result in Excel when a range includes blank cells below its data, as a \
         whole column does. {} formulas tried, with 2, 5 and 9 in A1:A3 and A4:A8 blank. Those that change in \
         the engine ({}): {}. `own/gaps.xlsx` has Excel's values for the lookups.",
        cases.len(),
        changed.len(),
        list(&changed)
    )?;
    Ok(())
}

fn array_table(out: &mut String) -> Result<()> {
    let cases = arrays::all()?;
    let mut by_result: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    for case in &cases {
        by_result.entry(case.observe()?).or_default().insert(case.name.to_string());
    }
    writeln!(out, "\n## Functions given a range where they take one value\n")?;
    writeln!(
        out,
        "In Excel these run once for each value, which is what makes `=SUMPRODUCT(ROUND(A1:A2,1))` add up \
         rounded numbers. `own/gaps.xlsx` has Excel's values: {} functions tried.\n",
        cases.len()
    )?;
    let labels = [
        ("first", "A wrong number, because part of the range is ignored"),
        ("error", "An error"),
        ("each", "Right"),
    ];
    by_label(out, &by_result, &labels)?;
    writeln!(
        out,
        "\nVLOOKUP, XLOOKUP and INDEX are left out of the list. The engine refuses them with \
         #UNSUPPORTED!. In `own/gaps.xlsx` they are entered as array formulas, and there Excel uses only \
         the first value of the range. What it does when they are typed normally still has to be checked \
         in desktop Excel."
    )?;
    Ok(())
}

fn computed_table(out: &mut String) -> Result<()> {
    let cases = computed::all()?;
    let mut by_result: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    for case in &cases {
        by_result.entry(case.observe()?).or_default().insert(format!("`={}`", case.example()));
    }
    writeln!(out, "\n## Functions given a calculated list\n")?;
    writeln!(
        out,
        "These functions take a range, and Excel gives the same result for a list worked out inside the \
         formula. {} formulas tried, with 2, 5 and 9 in A1:A3. No workbook here has Excel's values for \
         most of them, so the engine is compared with its own result for the plain range.\n",
        cases.len()
    )?;
    let labels = [("wrong", "Another value"), ("error", "An error")];
    by_label(out, &by_result, &labels)
}

fn by_label(
    out: &mut String,
    by_result: &BTreeMap<&str, BTreeSet<String>>,
    labels: &[(&str, &str)],
) -> Result<()> {
    let none = BTreeSet::new();
    for (key, label) in labels {
        let names = by_result.get(key).unwrap_or(&none);
        writeln!(out, "- {label} ({}): {}.", names.len(), list(names))?;
    }
    Ok(())
}

fn differences(
    out: &mut String,
    names: &[String],
    outcomes: &[Outcome],
    causes: &[Cause],
) -> Result<()> {
    let mut is_error = BTreeMap::new();
    for (name, outcome) in names.iter().zip(outcomes) {
        for m in &outcome.mismatches {
            let place = (name.as_str(), format!("{}!{}", m.sheet, m.cell));
            is_error.insert(place, matches!(m.engine, Value::Error(_)));
        }
    }
    let mut rows = Vec::new();
    for cause in causes {
        let cells = cause.cells.iter().flat_map(|(f, cells)| cells.keys().map(move |c| (f, c)));
        let kinds: Vec<bool> = cells
            .filter_map(|(file, cell)| is_error.get(&(file.as_str(), cell.clone())).copied())
            .collect();
        let errors = kinds.iter().filter(|e| **e).count();
        rows.push((kinds.len() - errors, errors, cause));
    }
    rows.sort_by_key(|(wrong, errors, _)| std::cmp::Reverse((*wrong, *errors)));
    let real = || rows.iter().filter(|(_, _, cause)| cause.id != SUITE_LIMIT);
    let wrong: usize = real().map(|r| r.0).sum();
    let errors: usize = real().map(|r| r.1).sum();
    let limits: usize = rows.iter().map(|r| r.0 + r.1).sum::<usize>() - wrong - errors;
    writeln!(out, "\n## Differences by cause\n")?;
    writeln!(
        out,
        "In {wrong} cells the engine gives a value that is not Excel's, with nothing to warn the reader. \
         In {errors} it shows an error, so nobody is misled but the formula does not work. \
         The other {limits} are formulas that the plugin's workbooks cannot hold.\n"
    )?;
    writeln!(out, "| Cause | Example | Excel | Engine | Wrong value | Error |")?;
    writeln!(out, "| --- | --- | --- | --- | ---: | ---: |")?;
    for (wrong, errors, cause) in rows {
        let [title, example, excel, engine] =
            [&cause.title, &cause.example, &cause.excel, &cause.engine]
                .map(|s| s.replace('|', "\\|"));
        writeln!(out, "| {title} | `{example}` | {excel} | {engine} | {wrong} | {errors} |")?;
    }
    Ok(())
}
