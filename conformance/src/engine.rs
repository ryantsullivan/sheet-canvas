//! The engine under test: the one the plugin uses, through the same interface. This file is the only
//! one that knows about it.

use std::collections::{BTreeSet, HashMap};

use ironcalc_base::expressions::parser::static_analysis::{
    add_implicit_intersection, remove_redundant_implicit_intersection,
};
use ironcalc_base::expressions::parser::stringify::to_english_string;
use ironcalc_base::expressions::parser::{Node, Parser, new_parser_english};
use ironcalc_base::expressions::types::CellReferenceRC;
use sheet_calc::Engine;
use sheet_model::calc::{
    CalcBook, CalcEngine, CalcName, CalcSheet, CalcTable, CellInput, CellRef, RangeRef,
};
use sheet_model::{CellPos, CellRange, CellValue, ErrorCode};

use crate::workbook::{Result, Value, Workbook};

/// The library that the shared engine calculates with.
pub const LIBRARY: &str = "IronCalc 0.9.1";

pub struct Recalculated {
    engine: Engine,
}

fn pos((row, column): (i32, i32)) -> CellPos {
    CellPos::new(row as u32, column as u32)
}

/// A formula as a person types it, without what the file format adds: prefixes, and functions that
/// stand for the `#` and `@` operators.
fn as_typed(stored: &str) -> String {
    let mut formula = String::new();
    // Quoted text keeps what looks like a prefix.
    for (i, part) in stored.split('"').enumerate() {
        if i > 0 {
            formula.push('"');
        }
        if i % 2 == 1 {
            formula.push_str(part);
            continue;
        }
        let mut plain = part.replace("_xlfn.SINGLE(", "@(");
        while let Some(start) = plain.find("_xlfn.ANCHORARRAY(") {
            let inside = start + "_xlfn.ANCHORARRAY(".len();
            let Some(length) = plain[inside..].find(')') else { break };
            let cell = plain[inside..inside + length].to_string();
            plain.replace_range(start..=inside + length, &format!("{cell}#"));
        }
        for prefix in ["_xlfn.", "_xlws.", "_xlpm."] {
            plain = plain.replace(prefix, "");
        }
        formula.push_str(&plain);
    }
    formula
}

/// Functions that can give a range or an array where nothing in the formula shows it.
const MAY_GIVE_MANY: [&str; 4] = ["INDIRECT(", "OFFSET(", "INDEX(", "TREND("];

/// A parser that knows which names stand for a range. IronCalc sees that only without the `$`.
fn parser_for(sheets: Vec<String>, names: &[CalcName]) -> Parser<'static> {
    let names = names.iter().map(|n| (n.name.clone(), n.sheet, n.formula[1..].replace('$', "")));
    new_parser_english(sheets, names.collect(), HashMap::new())
}

/// `add_implicit_intersection` lets `SUMIF` and its relatives take many criteria. In a formula that gives
/// no array Excel takes one, unless another function around them wants more.
fn one_criterion(node: &mut Node, at: &CellReferenceRC) {
    let name = to_english_string(node, at);
    match node {
        Node::OpSumKind { left, right, .. }
        | Node::OpProductKind { left, right, .. }
        | Node::OpPowerKind { left, right }
        | Node::OpConcatenateKind { left, right }
        | Node::CompareKind { left, right, .. } => {
            one_criterion(left, at);
            one_criterion(right, at);
        }
        Node::UnaryKind { right, .. } => one_criterion(right, at),
        Node::ImplicitIntersection { child, .. } => one_criterion(child, at),
        Node::FunctionKind { args, .. } => {
            let first = match name.split('(').next() {
                Some("SUMIF" | "COUNTIFS") => 1,
                Some("SUMIFS" | "AVERAGEIFS" | "MAXIFS" | "MINIFS") => 2,
                _ => return,
            };
            for criterion in args.iter_mut().skip(first).step_by(2) {
                if matches!(criterion, Node::RangeKind { .. }) {
                    let child = Box::new(criterion.clone());
                    *criterion = Node::ImplicitIntersection { automatic: false, child };
                }
            }
        }
        _ => {}
    }
}

/// Writes the `@` that Excel shows where a formula that gives no array takes one value from a range.
/// Text that needs none is returned as it is, because IronCalc drops some brackets when it writes. A
/// formula that would lose one that way is an error, so that the suite never calculates another one.
fn with_intersections(
    parser: &mut Parser,
    names: &[String],
    at: &CellReferenceRC,
    formula: String,
) -> Result<String> {
    let upper = formula.to_uppercase();
    if MAY_GIVE_MANY.iter().any(|name| upper.contains(name)) {
        return Ok(format!("@({formula})"));
    }
    // Structured references would need the tables, and a single cell needs no `@`.
    let has_range = formula.contains(':') || names.iter().any(|n| upper.contains(n.as_str()));
    if formula.contains('[') || !has_range {
        return Ok(formula);
    }
    let read = parser.parse(&formula, at);
    let mut marked = read.clone();
    add_implicit_intersection(&mut marked, true);
    one_criterion(&mut marked, at);
    if marked == read {
        return Ok(formula);
    }
    let text = to_english_string(&marked, at);
    let mut again = parser.parse(&text, at);
    remove_redundant_implicit_intersection(&mut again, true);
    remove_redundant_implicit_intersection(&mut marked, true);
    if again != marked {
        return Err(format!("={formula} needs an @, and would turn into ={text}").into());
    }
    Ok(text)
}

fn input(formula: String) -> CellInput {
    CellInput::Formula { formula: format!("={formula}") }
}

fn given(value: &Value) -> CellInput {
    CellInput::Value(match value {
        Value::Blank => CellValue::Blank,
        Value::Number(n) => CellValue::number(*n),
        Value::Text(t) => CellValue::Text(t.clone()),
        Value::Bool(b) => CellValue::Bool(*b),
        Value::Error(e) => CellValue::error(ErrorCode::parse(e).unwrap_or(ErrorCode::Unreadable)),
    })
}

/// Calculates the workbook with the clock set to `now` (milliseconds since 1970, UTC). The engine
/// gets the formulas and the typed values, never a result that Excel saved.
pub fn recalculate(workbook: &Workbook, now: i64) -> Result<Recalculated> {
    ironcalc_base::mock_time::set_mock_time(now);
    let mut book = CalcBook::default();
    let sheets = workbook.sheets.iter().map(|s| s.name.clone()).collect();
    book.names.extend(workbook.names.iter().map(|n| CalcName {
        name: n.name.clone(),
        formula: format!("={}", as_typed(&n.formula)),
        sheet: n.sheet.map(|i| i as u32),
    }));
    let mut parser = parser_for(sheets, &book.names);
    let names: Vec<String> = book.names.iter().map(|n| n.name.to_uppercase()).collect();
    for (i, sheet) in (0..).zip(&workbook.sheets) {
        let mut cells = Vec::new();
        for (&(row, column), cell) in &sheet.cells {
            let entered = match &cell.entered {
                Some(formula) if cell.array => input(as_typed(formula)),
                Some(formula) => {
                    let at = CellReferenceRC { sheet: sheet.name.clone(), row, column };
                    input(with_intersections(&mut parser, &names, &at, as_typed(formula))?)
                }
                // Filled by a formula in another cell.
                None if cell.formula.is_some() => continue,
                None => given(&cell.value),
            };
            cells.push((pos((row, column)), entered));
        }
        let (filtered, hidden): (Vec<_>, Vec<_>) =
            sheet.hidden.iter().partition(|row| sheet.filters_out(**row));
        let single = |rows: Vec<&i32>| rows.into_iter().map(|r| (*r as u32, *r as u32)).collect();
        book.sheets.push(CalcSheet {
            name: sheet.name.clone(),
            cells,
            hidden_rows: single(hidden),
            filtered_rows: single(filtered),
            ..CalcSheet::default()
        });
        // The workbook format has no tables without a header row.
        book.tables.extend(sheet.tables.iter().filter(|t| t.header).map(|t| CalcTable {
            name: t.name.clone(),
            range: RangeRef { sheet: i, range: CellRange::new(pos(t.range.0), pos(t.range.1)) },
            columns: t.columns.clone(),
            totals: t.totals,
        }));
    }
    calculate(&book)
}

fn calculate(book: &CalcBook) -> Result<Recalculated> {
    let mut engine = Engine::new();
    engine.load(book)?;
    engine.recalculate()?;
    Ok(Recalculated { engine })
}

impl Recalculated {
    pub fn value(&self, sheet: usize, row: i32, column: i32) -> Result<Value> {
        let at = CellRef { sheet: sheet as u32, cell: pos((row, column)) };
        Ok(match self.engine.value(at)? {
            CellValue::Blank => Value::Blank,
            CellValue::Number(n) => Value::Number(n),
            CellValue::Text(t) => Value::Text(t),
            CellValue::Bool(b) => Value::Bool(b),
            CellValue::Error { error } => Value::Error(error.as_str().to_string()),
        })
    }
}

/// A book of one sheet, with formulas far apart so that no result spills into the next one.
fn sheet_of(cells: Vec<(CellPos, CellInput)>) -> CalcBook {
    let sheet = CalcSheet { name: "Sheet1".into(), cells, ..CalcSheet::default() };
    CalcBook { sheets: vec![sheet], ..CalcBook::default() }
}

/// The functions, out of `names`, that the engine says it cannot calculate.
pub fn unsupported<'n>(names: impl IntoIterator<Item = &'n str>) -> Result<BTreeSet<&'n str>> {
    let names: Vec<&str> = names.into_iter().collect();
    let row = |i: usize| i as i32 * 100 + 1;
    let cells =
        names.iter().enumerate().map(|(i, name)| (pos((row(i), 1)), input(format!("{name}()"))));
    let done = calculate(&sheet_of(cells.collect()))?;
    let mut missing = BTreeSet::new();
    for (i, name) in names.into_iter().enumerate() {
        if let Value::Error(error) = done.value(0, row(i), 1)?
            && (error == "#UNSUPPORTED!" || error == "#NAME?")
        {
            missing.insert(name);
        }
    }
    Ok(missing)
}

/// The value of `formula` in D1 of a sheet with `column` in A1 and below.
pub fn evaluate(column: &[f64], formula: &str) -> Result<Value> {
    let mut cells: Vec<_> = (1..)
        .zip(column)
        .map(|(row, n)| (CellPos::new(row, 1), CellInput::Value(CellValue::number(*n))))
        .collect();
    cells.push((CellPos::new(1, 4), CellInput::Formula { formula: formula.to_string() }));
    calculate(&sheet_of(cells))?.value(0, 1, 4)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marked(formula: &str) -> Result<String> {
        let formula_of_name = "=Sheet1!$A$1:$A$3".to_string();
        let names = [CalcName { name: "Sales".into(), formula: formula_of_name, sheet: None }];
        let mut parser = parser_for(vec!["Sheet1".to_string()], &names);
        let at = CellReferenceRC { sheet: "Sheet1".to_string(), row: 2, column: 4 };
        with_intersections(&mut parser, &["SALES".to_string()], &at, formula.to_string())
    }

    #[test]
    fn a_range_where_one_value_goes_gets_an_at_sign() {
        assert_eq!(marked("SUM(A1:A3)").unwrap(), "SUM(A1:A3)");
        assert_eq!(marked("A1:A3*2").unwrap(), "@A1:A3*2");
        assert_eq!(marked("SUMIF(A1:A3,B1:C1,C1)").unwrap(), "SUMIF(A1:A3,@B1:C1,C1)");
        assert_eq!(marked("Sales*2").unwrap(), "@Sales*2");
        assert_eq!(marked("INDEX(A1:B3,2,0)").unwrap(), "@(INDEX(A1:B3,2,0))");
    }

    #[test]
    fn a_formula_that_would_lose_a_bracket_is_refused() {
        assert!(marked("(A1:A3=B1)&\"x\"").is_err());
    }
}
