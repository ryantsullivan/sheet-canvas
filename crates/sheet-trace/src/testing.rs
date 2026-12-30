//! Workbooks to test on, with a small calculator, so that values in tests are never made up.

use std::cell::RefCell;
use std::collections::HashMap;

use sheet_model::book::{Book, Files};
use sheet_model::calc::{CellInput, CellRef, RangeRef};
use sheet_model::{CellRange, CellValue, Date, ErrorCode};

use crate::graph::Graph;
use crate::model::Model;
use crate::parse::{Expr, Kind, Op, parse};

/// The bike share example, every file of it.
pub fn bike_share() -> Book {
    let files = [
        ("workbook.json", include_str!("../../../examples/bike-share.sheet/workbook.json")),
        ("styles.json", include_str!("../../../examples/bike-share.sheet/styles.json")),
        (
            "tables/stations.json",
            include_str!("../../../examples/bike-share.sheet/tables/stations.json"),
        ),
        (
            "sheets/inputs.cells",
            include_str!("../../../examples/bike-share.sheet/sheets/inputs.cells"),
        ),
        ("sheets/plan.cells", include_str!("../../../examples/bike-share.sheet/sheets/plan.cells")),
        (
            "sheets/stations.cells",
            include_str!("../../../examples/bike-share.sheet/sheets/stations.cells"),
        ),
        (
            "sheets/summary.cells",
            include_str!("../../../examples/bike-share.sheet/sheets/summary.cells"),
        ),
        (
            "comments/t-7k2m.json",
            include_str!("../../../examples/bike-share.sheet/comments/t-7k2m.json"),
        ),
        (
            "charts/revenue-and-cost.json",
            include_str!("../../../examples/bike-share.sheet/charts/revenue-and-cost.json"),
        ),
    ];
    read(files.map(|(path, text)| (path.to_string(), text.to_string())).into())
}

/// A workbook from the cells of its sheets, each as `(name, lines)`, and the rest of `workbook.json`.
pub fn book(sheets: &[(&str, &str)], names: &[(&str, &str)]) -> Book {
    let mut files = Files::new();
    let mut listed = Vec::new();
    for (name, lines) in sheets {
        let id = name.to_lowercase();
        files.insert(format!("sheets/{id}.cells"), format!("# sheet: {name}\n{}\n", lines.trim()));
        listed.push(serde_json::json!({ "id": id }));
    }
    let names: Vec<_> =
        names.iter().map(|(name, to)| serde_json::json!({ "name": name, "ref": to })).collect();
    let workbook = serde_json::json!({
        "version": 1, "name": "Test", "sheets": listed, "names": names,
    });
    files.insert("workbook.json".into(), workbook.to_string());
    read(files)
}

fn read(files: Files) -> Book {
    let (book, problems) = Book::read(&files).unwrap();
    assert_eq!(problems, []);
    book
}

pub fn model(book: &Book) -> Model<'_> {
    let kit = Box::leak(Box::new(sheet_kit::SheetKit::neutral()));
    let calc = Calc::new(book);
    Model::new(book, kit, move |at| calc.value(at))
}

pub fn at(model: &Model, address: &str) -> CellRef {
    let range = model.locate(address, None).unwrap_or_else(|| panic!("no {address}"));
    CellRef { sheet: range.sheet, cell: range.range.start }
}

/// Calculates the few functions the tests use.
struct Calc {
    graph: Graph,
    inputs: HashMap<CellRef, CellInput>,
    values: RefCell<HashMap<CellRef, CellValue>>,
}

enum Got {
    One(CellValue),
    Many(Vec<CellValue>),
}

type Calculated = Result<Got, ErrorCode>;

impl Calc {
    fn new(book: &Book) -> Self {
        let calc = book.calc();
        let sheets = (0..).zip(&calc.sheets);
        let inputs = sheets.flat_map(|(sheet, s)| {
            s.cells.iter().map(move |(cell, input)| (CellRef { sheet, cell: *cell }, input.clone()))
        });
        Self { graph: Graph::build(&calc), inputs: inputs.collect(), values: RefCell::default() }
    }

    fn value(&self, at: CellRef) -> CellValue {
        if let Some(value) = self.values.borrow().get(&at) {
            return value.clone();
        }
        // What it shows if it comes back to itself.
        self.values.borrow_mut().insert(at, CellValue::error(ErrorCode::Circular));
        let value = match self.inputs.get(&at) {
            None => CellValue::Blank,
            Some(CellInput::Value(value)) => value.clone(),
            Some(CellInput::Formula { formula }) => {
                let found = parse(formula)
                    .map_err(|_| ErrorCode::Unreadable)
                    .and_then(|expr| self.one(&expr, at));
                found.unwrap_or_else(CellValue::error)
            }
        };
        self.values.borrow_mut().insert(at, value.clone());
        value
    }

    fn one(&self, expr: &Expr, at: CellRef) -> Result<CellValue, ErrorCode> {
        match self.get(expr, at)? {
            Got::One(CellValue::Error { error }) => Err(error),
            Got::One(value) => Ok(value),
            Got::Many(_) => Err(ErrorCode::Value),
        }
    }

    fn number(&self, expr: &Expr, at: CellRef) -> Result<f64, ErrorCode> {
        match self.one(expr, at)? {
            CellValue::Blank => Ok(0.0),
            CellValue::Number(n) => Ok(n),
            CellValue::Bool(b) => Ok(f64::from(u8::from(b))),
            CellValue::Text(text) => text.parse().map_err(|_| ErrorCode::Value),
            CellValue::Error { error } => Err(error),
        }
    }

    fn get(&self, expr: &Expr, at: CellRef) -> Calculated {
        if let Some(RangeRef { sheet, range }) = self.graph.range(expr, at) {
            let value = |cell| self.value(CellRef { sheet, cell });
            return Ok(match range == CellRange::cell(range.start) {
                true => Got::One(value(range.start)),
                false => Got::Many(range.cells().map(value).collect()),
            });
        }
        let one = |value| Ok(Got::One(value));
        match &expr.kind {
            Kind::Number(n) => one(CellValue::Number(*n)),
            Kind::Text(text) => one(CellValue::Text(text.clone())),
            Kind::Bool(b) => one(CellValue::Bool(*b)),
            Kind::Error(error) => Err(*error),
            Kind::Negative(e) => one(CellValue::Number(-self.number(e, at)?)),
            Kind::Percent(e) => one(CellValue::Number(self.number(e, at)? / 100.0)),
            Kind::Binary(Op::Equal, a, b) => {
                one(CellValue::Bool(self.one(a, at)? == self.one(b, at)?))
            }
            Kind::Binary(op, a, b) => {
                let (a, b) = (self.number(a, at)?, self.number(b, at)?);
                one(match op {
                    Op::Plus => CellValue::Number(a + b),
                    Op::Minus => CellValue::Number(a - b),
                    Op::Times => CellValue::Number(a * b),
                    Op::Divide if b == 0.0 => return Err(ErrorCode::Div0),
                    Op::Divide => CellValue::Number(a / b),
                    Op::Greater => CellValue::Bool(a > b),
                    Op::Less => CellValue::Bool(a < b),
                    other => panic!("the test calculator has no {other:?}"),
                })
            }
            Kind::Call { name, args } => self.call(name, args, at),
            Kind::Name { .. } => Err(ErrorCode::Name),
            Kind::Spill(_) => Err(ErrorCode::Unsupported),
            other => panic!("the test calculator has no {other:?}"),
        }
    }

    fn call(&self, name: &str, args: &[Expr], at: CellRef) -> Calculated {
        let numbers = || {
            let mut out = Vec::new();
            for arg in args {
                let values = match self.get(arg, at)? {
                    Got::One(value) => vec![value],
                    Got::Many(values) => values,
                };
                for value in values {
                    match value {
                        CellValue::Number(n) => out.push(n),
                        CellValue::Error { error } => return Err(error),
                        _ => {}
                    }
                }
            }
            Ok(out)
        };
        let one = |n| Ok(Got::One(CellValue::Number(n)));
        match (name, args) {
            ("SUM", _) => one(numbers()?.iter().sum()),
            ("MAX", _) => one(numbers()?.into_iter().fold(f64::MIN, f64::max)),
            ("ROUND", [n, digits]) => {
                let by = 10f64.powf(self.number(digits, at)?);
                one((self.number(n, at)? * by).round() / by)
            }
            ("YEAR", [day]) => {
                let days = self.number(day, at)?;
                let year = (1900..2100).rfind(|year| {
                    let first: Date = format!("{year}-01-01").parse().unwrap();
                    first.serial() <= days
                });
                one(f64::from(year.unwrap()))
            }
            ("IF", [test, yes, no]) => {
                let yes_or_no = self.one(test, at)? == CellValue::Bool(true);
                self.get(if yes_or_no { yes } else { no }, at)
            }
            ("NA", []) => Err(ErrorCode::NotAvailable),
            _ => Err(ErrorCode::Unsupported),
        }
    }
}
