//! The formulas that stand for a pivot in a file calculate to the numbers of the pivot.

use sheet_calc::Engine;
use sheet_data::pivot::{Filter, Measure, Sort};
use sheet_data::{Datum, Field, Formulas, Grid, Plan, Tally, formulas};
use sheet_model::calc::{CalcBook, CalcEngine, CalcSheet, CalcTable, CellInput, CellRef, RangeRef};
use sheet_model::files::{Aggregate, Op, Period};
use sheet_model::{CellPos, CellRange, CellValue, Date};

const COLUMNS: [&str; 5] = ["Region", "Day", "Net, rides", "Open", "Code #"];

fn day(text: &str) -> CellValue {
    CellValue::Number(text.parse::<Date>().unwrap().serial())
}

fn text(text: &str) -> CellValue {
    CellValue::Text(text.into())
}

fn number(n: f64) -> CellValue {
    CellValue::Number(n)
}

fn rows() -> Vec<[CellValue; 5]> {
    let blank = CellValue::Blank;
    let yes = CellValue::Bool(true);
    let no = CellValue::Bool(false);
    vec![
        [text("North"), day("2027-01-05"), number(10.5), yes.clone(), text("A*1")],
        [text("south"), day("2027-01-20T18:30:00"), number(-5.0), no.clone(), text("A1")],
        [text("NORTH"), day("2027-02-28"), number(7.0), yes.clone(), text(">5")],
        [text("South"), day("2027-05-01"), blank.clone(), no, text("a-b")],
        [blank.clone(), day("2027-12-31T23:59:00"), number(1.0), blank.clone(), text("say \"hi\"")],
        [text("East"), blank.clone(), number(0.1), yes, blank.clone()],
        [text("East"), day("2028-01-01"), text("n/a"), blank, text("A*1")],
    ]
}

fn field(column: usize, by: Option<Period>) -> Field {
    Field { column, by, label: COLUMNS[column].into(), format: None }
}

fn measures(all: &[(Option<usize>, Aggregate)]) -> Vec<Measure> {
    let each = all.iter().map(|&(column, how)| Measure {
        column,
        how,
        label: format!("{how:?} {column:?}"),
        format: None,
    });
    each.collect()
}

fn plan(rows: Vec<Field>, columns: Vec<Field>) -> Plan {
    use Aggregate::*;
    Plan {
        reads: COLUMNS.map(String::from).to_vec(),
        rows,
        columns,
        values: measures(&[
            (Some(2), Sum),
            (None, Count),
            (Some(2), Count),
            (Some(2), Min),
            (Some(2), Max),
            (Some(2), Share),
        ]),
        filters: vec![],
        totals: true,
        sort: None,
        top: None,
    }
}

fn filter(column: usize, op: Op, values: &[CellValue], days: bool) -> Filter {
    Filter { column, op, values: values.to_vec(), to: None, days }
}

/// Works out the pivot and its formulas, and checks that every formula gives the pivot's number.
/// Gives how many there are.
fn agrees(plan: Plan) -> (usize, Grid, Formulas) {
    let mut tally = Tally::new(plan.clone());
    let rows = rows();
    for row in &rows {
        tally.row(&row.each_ref().map(Datum::from));
    }
    let (grid, keys) = tally.finish_with_keys().unwrap();
    let start = CellPos::new(3, 2);
    let columns = COLUMNS.map(String::from);
    let made = formulas(&plan, &keys, &grid, "Rides", &columns, start);

    let header = COLUMNS.map(|name| CellValue::Text(name.into()));
    let mut data = Vec::new();
    for (row, values) in (1..).zip([&header].into_iter().chain(&rows)) {
        let cells = (1..).zip(values).filter(|(_, value)| **value != CellValue::Blank);
        data.extend(cells.map(|(col, v)| (CellPos::new(row, col), CellInput::from(v.clone()))));
    }
    let mut pivot = Vec::new();
    for (i, (values, formulas)) in (0..).zip(grid.rows.iter().zip(&made.cells)) {
        for (j, (value, formula)) in (0..).zip(values.iter().zip(formulas)) {
            let input = match formula {
                Some(formula) => CellInput::Formula { formula: formula.clone() },
                None => CellInput::from(value.clone()),
            };
            pivot.push((CellPos::new(start.row + 1 + i, start.col + j), input));
        }
    }
    let sheet = |name: &str, cells: Vec<(CellPos, CellInput)>| -> CalcSheet {
        serde_json::from_value(serde_json::json!({ "name": name, "cells": cells })).unwrap()
    };
    let end = CellPos::new(rows.len() as u32 + 1, COLUMNS.len() as u32);
    let book = CalcBook {
        sheets: vec![sheet("Data", data), sheet("Pivot", pivot)],
        names: vec![],
        tables: vec![CalcTable {
            name: "Rides".into(),
            range: RangeRef { sheet: 0, range: CellRange::new(CellPos::new(1, 1), end) },
            columns: columns.to_vec(),
            totals: false,
        }],
        timezone: None,
    };
    let mut engine = Engine::new();
    engine.load(&book).unwrap();
    engine.recalculate().unwrap();
    let mut count = 0;
    for (i, (values, formulas)) in (0..).zip(grid.rows.iter().zip(&made.cells)) {
        for (j, (value, formula)) in (0..).zip(values.iter().zip(formulas)) {
            let Some(formula) = formula else { continue };
            count += 1;
            let cell = CellPos::new(start.row + 1 + i, start.col + j);
            let got = engine.value(CellRef { sheet: 1, cell }).unwrap();
            let same = match (&got, value) {
                (CellValue::Number(a), CellValue::Number(b)) => (a - b).abs() < 1e-9,
                (a, b) => a == b,
            };
            assert!(same, "{cell} holds {value:?}, and {formula} gives {got:?}");
        }
    }
    (count, grid, made)
}

#[test]
fn groups_of_every_kind() {
    let (count, _, made) = agrees(plan(vec![field(0, None)], vec![]));
    // Four groups and the total, six values each.
    assert_eq!((count, made.fixed.len()), (30, 0));
    assert_eq!(made.cells[0][1].as_deref(), Some("=SUMIFS(Rides[[Net, rides]],Rides[Region],$B4)"));
    for by in [Period::Day, Period::Week, Period::Month, Period::Quarter, Period::Year] {
        let (_, _, made) = agrees(plan(vec![field(1, Some(by))], vec![]));
        assert_eq!(made.fixed, [""; 0]);
        agrees(plan(vec![field(0, None)], vec![field(1, Some(by))]));
    }
    agrees(plan(vec![field(4, None), field(3, None)], vec![]));
    agrees(plan(vec![field(3, None)], vec![field(4, None)]));
    let (count, ..) = agrees(plan(vec![], vec![]));
    assert_eq!(count, 6);
}

#[test]
fn averages_and_what_has_no_formula() {
    let mut average = plan(vec![field(0, None)], vec![field(3, None)]);
    average.values = measures(&[(Some(2), Aggregate::Average), (Some(4), Aggregate::Distinct)]);
    let (count, grid, made) = agrees(average);
    assert!(count > 5);
    assert_eq!(made.fixed.len(), grid.columns.len() / 2);
    assert!(made.fixed.iter().all(|name| name.contains("Distinct")));
}

#[test]
fn the_groups_left_out_are_what_remains() {
    let mut top = plan(vec![field(0, None)], vec![]);
    top.sort = Some(Sort { value: 0, descending: true });
    top.top = Some(2);
    let (_, grid, made) = agrees(top);
    assert_eq!(grid.rows[2][0], text("Other"));
    let has: Vec<bool> = made.cells[2].iter().map(Option::is_some).collect();
    assert_eq!(has, [false, true, true, true, false, false, true]);
    assert_eq!(made.fixed.len(), 2);
}

#[test]
fn filters_become_criteria() {
    let filtered = |filters: Vec<Filter>| {
        let mut plan = plan(vec![field(0, None)], vec![]);
        plan.filters = filters;
        agrees(plan)
    };
    let all = |made: &Formulas| made.fixed.is_empty();
    let first = day("2027-02-28");
    for (op, days) in [
        (Op::Equal, true),
        (Op::Equal, false),
        (Op::NotEqual, false),
        (Op::Greater, true),
        (Op::GreaterOrEqual, true),
        (Op::Less, true),
        (Op::LessOrEqual, true),
        (Op::Greater, false),
        (Op::LessOrEqual, false),
    ] {
        assert!(
            all(&filtered(vec![filter(1, op, std::slice::from_ref(&first), days)]).2),
            "{op:?}"
        );
    }
    for day_of in ["2027-01-20", "2027-12-31"] {
        for op in [Op::Equal, Op::Greater, Op::Less, Op::LessOrEqual] {
            filtered(vec![filter(1, op, &[day(day_of)], true)]);
        }
    }
    let between = Filter { to: Some(day("2027-12-31")), ..filter(1, Op::Between, &[first], true) };
    assert!(all(&filtered(vec![between]).2));
    for value in
        [text("A*1"), text(">5"), text("A-B"), text("say \"hi\""), text(""), CellValue::Blank]
    {
        let one = std::slice::from_ref(&value);
        for op in [Op::Equal, Op::NotEqual] {
            assert!(all(&filtered(vec![filter(4, op, one, false)]).2), "{op:?} {value:?}");
        }
    }
    // Several values at once: sums and counts add up, the least and the most do not.
    let some = [text("a*1"), CellValue::Blank, text("A1"), text("A*1")];
    let (_, _, made) = filtered(vec![filter(4, Op::Equal, &some, false)]);
    assert_eq!(made.fixed.len(), 2);
    let (_, _, made) = filtered(vec![filter(4, Op::NotEqual, &some, false)]);
    assert!(all(&made));
    // A fraction stays out of the text, which Excel reads by the person's region.
    let (_, _, made) = filtered(vec![filter(2, Op::Greater, &[number(0.5)], false)]);
    assert!(made.cells[0][1].as_ref().unwrap().contains("Rides[[Net, rides]],\">\"&0.5"));
    assert!(all(&made));
    // No formula takes this many criteria, or tells codes apart after 15 digits.
    let many: Vec<CellValue> = (0..130).map(|n| text(&format!("x{n}"))).collect();
    let (count, ..) = filtered(vec![filter(4, Op::NotEqual, &many, false)]);
    assert_eq!(count, 0);
    let twice = [text("5"), text("05"), text("A1")];
    assert_eq!(filtered(vec![filter(4, Op::Equal, &twice, false)]).0, 0);
    let card = text("4000123412341231");
    assert_eq!(filtered(vec![filter(4, Op::Equal, &[card], false)]).0, 0);
    let open = filter(3, Op::Equal, &[CellValue::Bool(true)], false);
    let (_, _, made) = filtered(vec![open]);
    assert!(made.cells[0][1].as_ref().unwrap().contains("Rides[Open],\"=\"&TRUE"));
    assert!(all(&made));
}
