//! Why a cell shows an error, and which cell it began in.

use std::collections::HashSet;

use sheet_model::calc::CellRef;
use sheet_model::cells::Content;
use sheet_model::{CellRange, CellValue, ErrorCode, Spark};

use crate::fix::{missing_column, no_such_function};
use crate::graph::Formula;
use crate::model::{Model, is_number, plain};
use crate::parse::{Expr, Kind, Op, parse};

pub(crate) fn error(model: &Model, at: CellRef) -> Option<ErrorCode> {
    match model.value(at) {
        CellValue::Error { error } => Some(error),
        _ => None,
    }
}

/// The cell a formula has its error from: the first one it reads that shows the same error. Another
/// error in what it reads was caught on the way, or it would show that one.
pub(crate) fn passed_on(model: &Model, at: CellRef) -> Option<CellRef> {
    let own = error(model, at)?;
    let by = model.filled_by(at).unwrap_or(at);
    let reads = model.graph.formula(by)?.reads.iter().filter(|read| !read.place_only);
    let mut errors = reads.flat_map(|read| model.errors(read.range));
    errors.find(|(cell, code)| *code == own && *cell != at).map(|(cell, _)| cell)
}

/// The cell where an error began, following it back through the formulas that passed it on.
pub(crate) fn origin(model: &Model, at: CellRef) -> CellRef {
    let mut seen = HashSet::from([at]);
    let mut here = at;
    while let Some(next) = passed_on(model, here).filter(|next| seen.insert(*next)) {
        here = next;
    }
    here
}

/// Why the error in the cell where it began, as a sentence.
pub(crate) fn why(model: &Model, at: CellRef) -> String {
    let Some(code) = error(model, at) else { return String::new() };
    if let Some(filled) = model.result(at) {
        return match &filled.problem {
            Some(problem) if !filled.cut => {
                format!("The {} has no result here. {problem}", filled.by)
            }
            _ => format!("The {} reads this error from {}.", filled.by, filled.from),
        };
    }
    let Some(formula) = model.graph.formula(at) else {
        let typed = model.line(at).is_some_and(|line| line.content == Content::Error(code));
        return match (code, typed) {
            (ErrorCode::Unreadable, _) => "Its line in the file cannot be read.".into(),
            (_, true) => format!("{code} is typed in the cell."),
            _ => "The formula that fills it gives an error.".into(),
        };
    };
    if let Some(problem) = &formula.problem {
        return problem.message.clone();
    }
    let Ok(expr) = parse(&formula.text) else { return String::new() };
    because(model, at, code, formula, &expr)
}

/// Functions that never give #N/A themselves, among those that stand beside an `NA()`.
const NEVER_MISSES: [&str; 18] = [
    "IF", "IFERROR", "AND", "OR", "NOT", "ISBLANK", "ISNUMBER", "SUM", "SUMIF", "SUMIFS", "COUNT",
    "COUNTA", "COUNTIF", "COUNTIFS", "MIN", "MAX", "ROUND", "ABS",
];

fn because(model: &Model, at: CellRef, code: ErrorCode, formula: &Formula, expr: &Expr) -> String {
    let mut typed = false;
    let (mut says_none, mut can_miss) = (false, formula.dynamic);
    expr.each(&mut |part| match &part.kind {
        Kind::Error(error) => typed |= *error == code,
        Kind::Call { name, .. } if name == "NA" => says_none = true,
        Kind::Call { name, .. } => can_miss |= !NEVER_MISSES.contains(&name.as_str()),
        _ => {}
    });
    let called = |cell: CellRef| {
        let cited = model.cite_cell(cell);
        match cited.name.or(cited.label) {
            Some(what) => format!("{} ({what})", cited.address),
            None => cited.address,
        }
    };
    if let (ErrorCode::Name | ErrorCode::Ref, Some(gone)) = (code, missing_column(model, at, expr))
    {
        return format!("The table {} has no column called {}.", gone.table, gone.column);
    }
    if let (ErrorCode::Value, Some(Err(why))) = (code, Spark::read(&formula.text)) {
        return why;
    }
    match code {
        ErrorCode::Ref if typed => "It read cells that have been deleted.".into(),
        ErrorCode::Ref if !formula.unknown.is_empty() => {
            format!("Nothing in this workbook is called {}.", formula.unknown.join(" or "))
        }
        ErrorCode::Ref => "It asks for a row, a column or a place that is not there.".into(),
        ErrorCode::Name => match &formula.unknown[..] {
            [] => match no_such_function(model, expr) {
                Some((name, _)) if name == "SPARKLINE" => {
                    "SPARKLINE draws a chart in its cell, so it has to be all of the formula.".into()
                }
                Some((name, _)) => format!("There is no function called {name}."),
                None => "It uses a function or a name that does not exist.".into(),
            },
            [name] if let_down(model, name).is_some() => let_down(model, name).unwrap_or_default(),
            unknown => format!("Nothing in this workbook is called {}.", unknown.join(" or ")),
        },
        ErrorCode::Div0 => match divisor(model, expr, at) {
            Some(by) if model.is_blank(by) => format!("It divides by {}, which is empty.", called(by)),
            Some(by) => format!("It divides by {}, which is 0.", called(by)),
            None => "It divides by 0, or averages cells that hold no numbers.".into(),
        },
        ErrorCode::Value => match culprit(model, expr, at) {
            Some(cell) => {
                format!("It calculates with {}, which holds the text \"{}\".", called(cell), short(&plain(&model.value(cell))))
            }
            None => "It uses a value of the wrong kind, such as text where a number belongs.".into(),
        },
        ErrorCode::NotAvailable if says_none && !can_miss && !typed => {
            "The formula says with NA() that there is no value here.".into()
        }
        ErrorCode::NotAvailable => match lookup(model, expr, at) {
            Some(cell) => format!("It looks for {}, from {}, and does not find it.", quoted(model, cell), called(cell)),
            None => "It looks for something that is not there.".into(),
        },
        ErrorCode::Num => "It gives a number that cannot be shown, or a function cannot use the number it was given.".into(),
        ErrorCode::Spill => "The cells it would fill already hold something.".into(),
        ErrorCode::Circular => "It depends on itself.".into(),
        ErrorCode::Unsupported => "It uses something this canvas cannot calculate.".into(),
        _ => format!("It gives {code}."),
    }
}

/// Why a linked source or a pivot that is there cannot be used by its name.
pub(crate) fn let_down(model: &Model, name: &str) -> Option<String> {
    let filled = model.result_named(name)?;
    Some(format!("The {} cannot be used here. {}", filled.by, filled.problem.as_ref()?))
}

/// The one cell a part of a formula stands for.
pub(crate) fn one_cell(model: &Model, expr: &Expr, at: CellRef) -> Option<CellRef> {
    let range = model.graph.range(expr, at)?;
    (range.range == CellRange::cell(range.range.start))
        .then_some(CellRef { sheet: range.sheet, cell: range.range.start })
}

/// The cell a formula divides by that is 0 or empty.
pub(crate) fn divisor(model: &Model, expr: &Expr, at: CellRef) -> Option<CellRef> {
    let mut found = None;
    expr.each(&mut |part| {
        if let Kind::Binary(Op::Divide, _, by) = &part.kind {
            found = found.or_else(|| one_cell(model, by, at).filter(|by| is_zero(model, *by)));
        }
    });
    found
}

const LOOKUPS: [&str; 5] = ["VLOOKUP", "HLOOKUP", "XLOOKUP", "MATCH", "XMATCH"];

/// The cell with what a formula looks for, when nothing else in the formula can miss.
pub(crate) fn lookup(model: &Model, expr: &Expr, at: CellRef) -> Option<CellRef> {
    let (mut found, mut others) = (None, false);
    expr.each(&mut |part| {
        let Kind::Call { name, args } = &part.kind else { return };
        if LOOKUPS.contains(&name.as_str()) && found.is_none() {
            found = args.first();
        } else {
            others |= name != "INDEX" && !NEVER_MISSES.contains(&name.as_str());
        }
    });
    let cell = one_cell(model, found.filter(|_| !others)?, at)?;
    let is_there = !matches!(model.value(cell), CellValue::Blank | CellValue::Error { .. });
    is_there.then_some(cell)
}

/// The start of a long text.
fn short(text: &str) -> String {
    const MOST: usize = 60;
    match text.char_indices().nth(MOST) {
        Some((end, _)) => format!("{}…", text[..end].trim_end()),
        None => text.to_string(),
    }
}

/// A value as it shows, with quotes around text.
fn quoted(model: &Model, at: CellRef) -> String {
    match model.value(at) {
        CellValue::Text(text) => format!("\"{}\"", short(&text)),
        _ => model.shown(at),
    }
}

fn is_zero(model: &Model, at: CellRef) -> bool {
    matches!(model.value(at), CellValue::Blank | CellValue::Number(0.0))
}

/// The cell whose text a calculation fails on. Text that reads as a number is calculated with.
pub(crate) fn culprit(model: &Model, expr: &Expr, at: CellRef) -> Option<CellRef> {
    let cells = text_operands(model, expr, at);
    let fails = |cell: &&CellRef| !is_number(&plain(&model.value(**cell)));
    cells.iter().find(fails).copied()
}

/// The single cells holding text that a formula does arithmetic on.
pub(crate) fn text_operands(model: &Model, expr: &Expr, at: CellRef) -> Vec<CellRef> {
    let mut found = Vec::new();
    let mut check = |operand: &Expr| {
        if let Some(cell) = one_cell(model, operand, at)
            && matches!(model.value(cell), CellValue::Text(_))
            && !found.contains(&cell)
        {
            found.push(cell);
        }
    };
    expr.each(&mut |part| match &part.kind {
        Kind::Binary(op, a, b) if op.is_arithmetic() => {
            check(a);
            check(b);
        }
        Kind::Negative(e) | Kind::Percent(e) => check(e),
        _ => {}
    });
    found
}
