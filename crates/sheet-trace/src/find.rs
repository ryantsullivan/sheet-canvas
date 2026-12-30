//! Looking for a value, a word, a function or a name anywhere in a workbook.

use serde::Serialize;
use sheet_model::calc::{CellRef, RangeRef};
use sheet_model::cells::Content;
use sheet_model::reference::SheetRange;
use sheet_model::{CellPos, CellRange, CellValue, MAX_COLS, MAX_ROWS, Role};

use crate::graph::whole;
use crate::model::{Cited, Model, plain, rectangles};
use crate::parse::{Kind, parse};

/// Where to look.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Find<'a> {
    pub text: &'a str,
    /// What cells show and hold.
    pub values: bool,
    /// The text of formulas, and the numbers typed in them.
    pub formulas: bool,
    /// Defined names, tables and sheets.
    pub names: bool,
    /// Only on this sheet, by its place.
    pub sheet: Option<u32>,
    pub limit: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Found {
    pub matches: Vec<Match>,
    /// How many there are, the ones past the limit included.
    pub total: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum In {
    Value,
    Formula,
    Name,
    Table,
    Sheet,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Match {
    #[serde(rename = "in")]
    pub place: In,
    #[serde(flatten)]
    pub cited: Cited,
    /// For a formula, that of the first cell. For a name, what it stands for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub formula: Option<String>,
}

pub fn find(model: &Model, what: Find) -> Found {
    let text = what.text.trim().to_lowercase();
    let mut matches = Vec::new();
    if text.is_empty() {
        return Found { matches, total: 0 };
    }
    if what.names {
        names(model, &text, what.sheet, &mut matches);
    }
    let number = number(&text);
    let mut in_formulas = Vec::new();
    let mut in_values = Vec::new();
    for (at, line) in model.all_lines().filter(|(at, _)| what.sheet.is_none_or(|on| on == at.sheet))
    {
        if let Content::Formula(formula) = &line.content {
            let has = match number {
                // `5` is not to be found in `B5` or `15`.
                Some(number) => holds_number(formula, number),
                None => formula.to_lowercase().contains(&text),
            };
            if what.formulas && has {
                in_formulas.push(at);
                continue;
            }
        }
        if what.values && line.content != Content::Blank && shows(model, at, &text, number) {
            in_values.push(at);
        }
    }
    if what.values {
        let sheets = 0..model.graph.sheets().len() as u32;
        for sheet in sheets.filter(|at| what.sheet.is_none_or(|on| on == *at)) {
            let all = CellRange::new(CellPos::new(1, 1), CellPos::new(MAX_ROWS, MAX_COLS));
            let filled = model.spilled(RangeRef { sheet, range: all }).map(|(at, _)| at);
            in_values.extend(filled.filter(|at| shows(model, *at, &text, number)));
        }
        in_values.sort_unstable();
    }
    let formulas = rectangles(in_formulas.into_iter().map(|at| (at, model.kinship(at))));
    let mut total = matches.len() + formulas.len() + in_values.len();
    for range in formulas.into_iter().take(what.limit.saturating_sub(matches.len())) {
        let first = CellRef { sheet: range.sheet, cell: range.range.start };
        matches.push(Match {
            place: In::Formula,
            cited: model.cite(range),
            formula: model.graph.formula(first).map(|f| f.text.clone()),
        });
    }
    // What a cell is called matters more than another cell that happens to hold the same word.
    in_values.sort_by_key(|at| !matches!(model.role(*at), Some(Role::Label | Role::Header)));
    for at in in_values.into_iter().take(what.limit.saturating_sub(matches.len())) {
        let formula = model.graph.formula(at).map(|f| f.text.clone());
        matches.push(Match { place: In::Value, cited: model.cite(whole(at)), formula });
    }
    matches.truncate(what.limit);
    total = total.max(matches.len());
    Found { matches, total }
}

fn names(model: &Model, text: &str, sheet: Option<u32>, matches: &mut Vec<Match>) {
    let has = |name: &str| name.to_lowercase().contains(text);
    let on = |at: Option<u32>| sheet.is_none() || sheet == at;
    for name in model.book.workbook.names.iter().filter(|name| has(&name.name)) {
        let range = model.named(name);
        if !on(range.map(|range| range.sheet)) {
            continue;
        }
        let mut cited = range.map(|range| model.cite(range)).unwrap_or_default();
        cited.name = Some(name.name.clone());
        let formula = Some(name.refers_to.clone());
        matches.push(Match { place: In::Name, cited, formula });
    }
    for table in model.book.tables.values() {
        let Ok(at) = table.range.parse::<SheetRange>() else { continue };
        let range = model.locate(&at.to_string(), None);
        if !on(range.map(|range| range.sheet))
            || !(has(&table.name) || table.columns.iter().any(|c| has(c)))
        {
            continue;
        }
        let cited =
            Cited { address: at.to_string(), name: Some(table.name.clone()), ..Cited::default() };
        matches.push(Match { place: In::Table, cited, formula: None });
    }
    for (i, name) in (0..).zip(model.graph.sheets()).filter(|(i, name)| on(Some(*i)) && has(name)) {
        let used = model.lines().filter(|(at, _)| at.sheet == i);
        let end = used
            .map(|(at, _)| (at.cell.row, at.cell.col))
            .fold((1, 1), |a, b| (a.0.max(b.0), a.1.max(b.1)));
        let first = whole(CellRef { sheet: i, cell: CellPos::new(1, 1) });
        let range = CellRange::new(first.range.start, CellPos::new(end.0, end.1));
        let address = model.graph.address(RangeRef { sheet: i, range });
        let cited = Cited { address, name: Some(name.clone()), ..Cited::default() };
        matches.push(Match { place: In::Sheet, cited, formula: None });
    }
}

/// The number a person typed, however they wrote it: `$1,200`, `12%` or `0.12`.
fn number(text: &str) -> Option<f64> {
    let bare = bare(text);
    let n = |text: &str| text.parse::<f64>().ok().filter(|n| n.is_finite());
    match bare.strip_suffix('%') {
        Some(percent) => n(percent).map(|n| n / 100.0),
        None => n(&bare),
    }
}

/// A shown number without its currency signs, separators and spaces.
fn bare(text: &str) -> String {
    text.chars()
        .filter(|c| !matches!(c, '$' | '€' | '£' | '¥' | ',') && !c.is_whitespace())
        .collect()
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= a.abs().max(b.abs()) * 1e-9
}

fn holds_number(formula: &str, number: f64) -> bool {
    let mut found = false;
    if let Ok(expr) = parse(formula) {
        expr.each(&mut |part| match &part.kind {
            Kind::Number(n) => found |= close(*n, number),
            Kind::Percent(of) => {
                found |= matches!(of.kind, Kind::Number(n) if close(n / 100.0, number));
            }
            _ => {}
        });
    }
    found
}

/// Whether a cell holds a number, or shows it rounded as it was typed, or has a text in it.
fn shows(model: &Model, at: CellRef, text: &str, number: Option<f64>) -> bool {
    let value = model.value(at);
    match (&value, number) {
        (CellValue::Blank, _) => false,
        (CellValue::Number(n), Some(number)) => {
            let shown = model.shown(at);
            close(*n, number)
                || bare(&shown) == bare(text)
                // A year or a day is part of what a date shows.
                || model.is_date(at) && shown.contains(text)
        }
        _ => {
            plain(&value).to_lowercase().contains(text)
                || model.shown(at).to_lowercase().contains(text)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{bike_share, model};

    #[test]
    fn values_formulas_and_names_are_found() {
        let book = bike_share();
        let model = model(&book);
        let all =
            |text| Find { text, values: true, formulas: true, names: true, sheet: None, limit: 20 };
        let found = |what: Find| {
            let found = find(&model, what);
            let list = found.matches.iter().map(|m| format!("{:?} {}", m.place, m.cited.address));
            (list.collect::<Vec<_>>(), found.total)
        };
        let of = |text| found(all(text)).0;
        assert_eq!(of("1,108,800"), ["Value Plan!B4"]);
        assert_eq!(of("$1,108,800"), ["Value Plan!B4"]);
        assert_eq!(of("0.3"), ["Formula Summary!B4"]);
        assert_eq!(of("30%"), ["Formula Summary!B4"]);
        assert_eq!(of("33.8%"), ["Value Summary!B3"]);
        assert_eq!(of("revenueperride"), ["Name Inputs!B5", "Formula Plan!B4:D4"]);
        assert_eq!(of("round("), ["Formula Plan!B9:D9"]);
        assert_eq!(
            of("rides per bike"),
            ["Table Stations!A1:D5", "Value Inputs!A4", "Value Stations!D1"]
        );
        assert_eq!(of("summary"), ["Sheet Summary!A1:B5"]);
        assert_eq!(of("nothing like this"), [""; 0]);
        assert_eq!(of("  "), [""; 0]);

        let (few, total) = found(Find { limit: 1, ..all("cost") });
        assert_eq!(few.len(), 1);
        assert!(total > 5);
        let stations = model.graph.sheet("Stations");
        assert_eq!(
            found(Find { sheet: stations, names: false, ..all("mill") }).0,
            ["Value Stations!A3"]
        );
    }

    #[test]
    fn a_year_finds_the_dates_that_show_it() {
        let book = crate::testing::book(&[("Plan", "B5   2026-01-01  fmt:month\nB6   20261")], &[]);
        let model = model(&book);
        let what = Find {
            text: "2026",
            values: true,
            formulas: false,
            names: false,
            sheet: None,
            limit: 50,
        };
        let found = find(&model, what);
        assert_eq!(found.matches.iter().map(|m| &m.cited.address).collect::<Vec<_>>(), ["Plan!B5"]);
    }
}
