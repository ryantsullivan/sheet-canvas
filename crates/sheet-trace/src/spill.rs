//! Which cells array formulas fill besides their own. The files do not say it, so it is read from the
//! values: such a cell holds one, and has no content of its own.

use std::collections::BTreeMap;

use sheet_model::calc::{CellRef, RangeRef};
use sheet_model::{CellPos, CellRange, MAX_COLS, MAX_ROWS};

use crate::graph::Graph;
use crate::parse::{Expr, Kind, parse};

/// How many cells one array can fill to be followed.
const MOST: u64 = 1_100_000;

/// Functions that give one value whatever they are given.
const ONE_VALUE: [&str; 40] = [
    "SUM",
    "SUMPRODUCT",
    "SUMSQ",
    "PRODUCT",
    "AVERAGE",
    "AVERAGEA",
    "MEDIAN",
    "MIN",
    "MINA",
    "MAX",
    "MAXA",
    "COUNT",
    "COUNTA",
    "COUNTBLANK",
    "SUBTOTAL",
    "AGGREGATE",
    "AND",
    "OR",
    "XOR",
    "CONCAT",
    "TEXTJOIN",
    "ROWS",
    "COLUMNS",
    "STDEV",
    "STDEV.S",
    "STDEV.P",
    "VAR",
    "VAR.S",
    "VAR.P",
    "NPV",
    "XNPV",
    "IRR",
    "XIRR",
    "MIRR",
    "CORREL",
    "SLOPE",
    "INTERCEPT",
    "RSQ",
    "NA",
    "TODAY",
];
/// Functions that give a value for each one of this argument, whatever the size of the others.
const BY_ARGUMENT: [(&str, usize); 9] = [
    ("SUMIF", 1),
    ("COUNTIF", 1),
    ("AVERAGEIF", 1),
    ("MATCH", 0),
    ("XMATCH", 0),
    ("VLOOKUP", 0),
    ("HLOOKUP", 0),
    ("LARGE", 1),
    ("SMALL", 1),
];
/// Functions that can give an array from single values.
const MAKES_ARRAYS: [&str; 12] = [
    "SEQUENCE",
    "RANDARRAY",
    "MAKEARRAY",
    "TEXTSPLIT",
    "MUNIT",
    "OFFSET",
    "INDIRECT",
    "LET",
    "LAMBDA",
    "EXPAND",
    "HSTACK",
    "VSTACK",
];

#[derive(Default)]
pub(crate) struct Spills {
    /// All the cells of each array, by the cell of its formula.
    pub arrays: BTreeMap<CellRef, RangeRef>,
    /// The cell of the formula that fills a row, by sheet and column.
    pub from: BTreeMap<(u32, u32), BTreeMap<u32, CellRef>>,
}

impl Spills {
    /// `is_free` says whether a cell holds a value without content of its own. In reading order, the
    /// first formula beside such a cell that can give an array is the one that fills it. One whose
    /// cells would not make a whole rectangle waits until the others have theirs.
    pub fn find(graph: &Graph, is_free: impl Fn(CellRef) -> bool) -> Self {
        let mut spills = Self::default();
        let mut waiting = Vec::new();
        for (at, formula) in graph.formulas() {
            if !spills.claim(graph, &is_free, at, &formula.text) {
                waiting.push((at, formula));
            }
        }
        for (at, formula) in waiting {
            spills.claim(graph, &is_free, at, &formula.text);
        }
        spills
    }

    /// Gives a formula the cells it fills. False when they do not make a whole rectangle.
    fn claim(
        &mut self,
        graph: &Graph,
        is_free: &impl Fn(CellRef) -> bool,
        at: CellRef,
        text: &str,
    ) -> bool {
        let CellPos { row, col } = at.cell;
        let is_open = |row, col| {
            let taken = self.from.get(&(at.sheet, col));
            taken.is_none_or(|rows| !rows.contains_key(&row))
                && is_free(CellRef { sheet: at.sheet, cell: CellPos::new(row, col) })
        };
        let is_beside =
            col < MAX_COLS && is_open(row, col + 1) || row < MAX_ROWS && is_open(row + 1, col);
        if !is_beside || !parse(text).is_ok_and(|expr| can_fill(graph, &expr, at)) {
            return true;
        }
        let right = (col + 1..=MAX_COLS).take_while(|col| is_open(row, *col)).last();
        let down = (row + 1..=MAX_ROWS).take_while(|row| is_open(*row, col)).last();
        let range =
            CellRange::new(at.cell, CellPos::new(down.unwrap_or(row), right.unwrap_or(col)));
        if u64::from(range.rows()) * u64::from(range.cols()) > MOST {
            return true;
        }
        if !range.cells().all(|cell| cell == at.cell || is_open(cell.row, cell.col)) {
            return false;
        }
        for cell in range.cells().filter(|cell| *cell != at.cell) {
            self.from.entry((at.sheet, cell.col)).or_default().insert(cell.row, at);
        }
        self.arrays.insert(at, RangeRef { sheet: at.sheet, range });
        true
    }
}

/// Whether a part of a formula can give more than one value.
pub(crate) fn can_fill(graph: &Graph, expr: &Expr, at: CellRef) -> bool {
    let is_many = |range: RangeRef| range.range.start != range.range.end;
    if let Some(range) = graph.range(expr, at) {
        return is_many(range);
    }
    let fills = |expr: &Expr| can_fill(graph, expr, at);
    match &expr.kind {
        Kind::Single(_) => false,
        Kind::Name { .. } | Kind::Array(_) | Kind::Spill(_) | Kind::Apply { .. } => true,
        Kind::Call { name, args } => {
            let name = name.as_str();
            let is_one =
                |arg: &Expr| !fills(arg) && !matches!(arg.kind, Kind::Missing | Kind::Number(0.0));
            if ONE_VALUE.contains(&name) {
                return false;
            }
            if let Some((_, by)) = BY_ARGUMENT.iter().find(|(of, _)| *of == name) {
                return args.get(*by).is_some_and(fills);
            }
            match (name, &args[..]) {
                ("INDEX", [_, row, col]) => !(is_one(row) && is_one(col)),
                ("INDEX", [from, one]) => {
                    let is_line = |r: RangeRef| r.range.rows() == 1 || r.range.cols() == 1;
                    !(is_one(one) && graph.range(from, at).is_some_and(is_line))
                }
                ("XLOOKUP", [what, _, from, ..]) => {
                    let is_block = |r: RangeRef| r.range.rows() > 1 && r.range.cols() > 1;
                    fills(what) || graph.range(from, at).is_none_or(is_block)
                }
                _ => MAKES_ARRAYS.contains(&name) || args.iter().any(fills),
            }
        }
        _ => expr.children().into_iter().any(fills),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formulas_that_can_fill_other_cells() {
        let graph = Graph::default();
        let at = CellRef { sheet: 0, cell: CellPos::new(20, 9) };
        for (formula, fills) in [
            ("=A1:A5*2", true),
            ("=SORT(A1:B5)", true),
            ("=SEQUENCE(4)", true),
            ("=IF(A1:A5>0,1,0)", true),
            ("=INDEX(A1:C5,0,2)", true),
            ("=XLOOKUP(E1,A1:A5,B1:D5)", true),
            ("=SUM(A1:A5)", false),
            ("=YEAR(A1)+1", false),
            ("=INDEX(A1:A5,3)", false),
            ("=VLOOKUP(E1,A1:D5,2,FALSE)", false),
            ("=XLOOKUP(E1,A1:A5,B1:B5)", false),
            ("=@A1:A5", false),
        ] {
            assert_eq!(can_fill(&graph, &parse(formula).unwrap(), at), fills, "{formula}");
        }
    }
}
