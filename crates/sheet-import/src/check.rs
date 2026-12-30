//! Holds what a workbook calculates here against what Excel had worked out when it saved the file.

use std::collections::{BTreeMap, HashSet};

use sheet_model::calc::{CalcBook, CellRef, RangeRef};
use sheet_model::{CellPos, CellRange, CellValue, ErrorCode};
use sheet_trace::parse::{Expr, Kind, parse};

use crate::Import;
use sheet_trace::Graph;
use sheet_trace::graph::whole;

/// Numbers this close, for their size, are the same. Functions that search for their answer, such as
/// `XIRR`, stop a little before or after Excel does.
const CLOSE: f64 = 1e-7;

/// Functions that give something else each time, or on each computer.
const MOVING: [&str; 7] = ["NOW", "TODAY", "RAND", "RANDBETWEEN", "RANDARRAY", "CELL", "INFO"];

/// A cell that shows something else than it did in Excel.
#[derive(Clone, Debug, PartialEq)]
pub struct Different {
    pub at: CellRef,
    pub excel: CellValue,
    pub here: CellValue,
    /// It reads a cell that differs as well, so that one may be all there is to it.
    pub follows: bool,
}

/// What came of the comparison.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Compared {
    pub same: usize,
    /// Cells that depend on the time, on chance or on the computer, which nothing can be said of.
    pub moving: usize,
    /// In reading order, sheet by sheet.
    pub different: Vec<Different>,
}

/// What each cell changes, formulas that fill several cells included.
pub(crate) struct Steps<'a> {
    graph: &'a Graph,
    /// The cells of each sheet with a value in the file, in the order of the sheets.
    saved: Vec<Option<&'a BTreeMap<CellPos, CellValue>>>,
    arrays: Vec<RangeRef>,
}

impl<'a> Steps<'a> {
    pub fn new(
        graph: &'a Graph,
        ids: &[String],
        arrays: &BTreeMap<String, Vec<CellRange>>,
        saved: &'a BTreeMap<String, BTreeMap<CellPos, CellValue>>,
    ) -> Self {
        let own = (0..).zip(ids).flat_map(|(sheet, id)| {
            let own = arrays.get(id).into_iter().flatten();
            own.map(move |range| RangeRef { sheet, range: *range })
        });
        let arrays = own.collect();
        Self { graph, saved: ids.iter().map(|id| saved.get(id)).collect(), arrays }
    }

    /// What reads a cell, or is filled along with it.
    pub fn after(&self, at: CellRef) -> Vec<CellRef> {
        let arrays = self.arrays.iter();
        let begun = arrays.filter(|one| one.sheet == at.sheet && one.range.start == at.cell);
        // The range is what the file says, and can be far larger than what it has values for.
        let own = self.saved.get(at.sheet as usize).copied().flatten();
        let filled = begun.filter_map(|one| Some((one.range, own?))).flat_map(|(range, own)| {
            let cells = own.range(range.start..=range.end).map(|(cell, _)| *cell);
            cells.filter(move |cell| *cell != range.start && range.contains(*cell))
        });
        let filled = filled.map(|cell| CellRef { cell, ..at });
        self.graph.readers(whole(at)).into_iter().chain(filled).collect()
    }
}

/// Compares the calculated `book`, whose sheets are in the order of `ids`, with what the file had.
pub fn compare(
    import: &Import,
    ids: &[String],
    book: &CalcBook,
    value: impl Fn(CellRef) -> CellValue,
) -> Compared {
    let graph = Graph::build(book);
    let steps = Steps::new(&graph, ids, &import.arrays, &import.saved);
    let index = |id: &String| ids.iter().position(|own| own == id).map(|at| at as u32);
    let feeds = import.feeds.iter().filter_map(|(from, reads, to, fills)| {
        let place = |sheet, range: &CellRange| RangeRef { sheet, range: *range };
        Some((place(index(from)?, reads), graph.readers(place(index(to)?, fills))))
    });
    let feeds: Vec<(RangeRef, Vec<CellRef>)> = feeds.collect();
    // What reads a pivot follows the data of the pivot.
    let next = |at: CellRef| {
        let is_in = |own: &RangeRef| own.sheet == at.sheet && own.range.contains(at.cell);
        let fed = feeds.iter().filter(|(reads, _)| is_in(reads));
        let fed = fed.flat_map(|(_, readers)| readers.iter().copied());
        steps.after(at).into_iter().chain(fed).collect::<Vec<_>>()
    };
    let moving = moving(book, &graph, &next);
    let mut out = Compared::default();
    for (sheet, cells) in (0..).zip(ids.iter().map(|id| import.saved.get(id))) {
        for (cell, excel) in cells.into_iter().flatten() {
            let at = CellRef { sheet, cell: *cell };
            let here = value(at);
            if is_same(excel, &here) {
                out.same += 1;
            } else if moving.contains(&at) {
                out.moving += 1;
            } else {
                out.different.push(Different { at, excel: excel.clone(), here, follows: false });
            }
        }
    }
    let differs: HashSet<CellRef> = out.different.iter().map(|one| one.at).collect();
    let after: HashSet<CellRef> = differs.iter().flat_map(|at| next(*at)).collect();
    let mut reached = HashSet::new();
    let reach = |from: CellRef, reached: &mut HashSet<CellRef>| {
        let mut from = vec![from];
        while let Some(at) = from.pop() {
            from.extend(
                next(at).into_iter().filter(|at| differs.contains(at) && reached.insert(*at)),
            );
        }
    };
    differs.iter().filter(|at| !after.contains(at)).for_each(|at| reach(*at, &mut reached));
    // In a circle every cell follows another, so its first one stands for it.
    for one in &mut out.different {
        one.follows = after.contains(&one.at);
        if one.follows && !reached.contains(&one.at) {
            one.follows = false;
            reach(one.at, &mut reached);
        }
    }
    out
}

pub(crate) fn is_same(excel: &CellValue, here: &CellValue) -> bool {
    let is_nothing = |value: &CellValue| match value {
        CellValue::Blank => true,
        CellValue::Text(text) => text.is_empty(),
        _ => false,
    };
    match (excel, here) {
        (CellValue::Number(a), CellValue::Number(b)) => {
            let (gap, size) = ((a - b).abs(), a.abs().max(b.abs()));
            // What is left when large numbers cancel out is noise, and Excel often shows it as zero.
            gap <= size * CLOSE || gap < 1e-12
        }
        // Excel writes errors that are newer than the file format as this one.
        (CellValue::Error { error: ErrorCode::Value }, CellValue::Error { error }) => matches!(
            error,
            ErrorCode::Value | ErrorCode::Spill | ErrorCode::Calc | ErrorCode::Field
        ),
        (a, b) if is_nothing(a) && is_nothing(b) => true,
        (a, b) => a == b,
    }
}

/// Every cell whose value moves, by itself or through what it reads.
pub(crate) fn moving(
    book: &CalcBook,
    graph: &Graph,
    after: &dyn Fn(CellRef) -> Vec<CellRef>,
) -> HashSet<CellRef> {
    let moves = |formula: &str, names: &HashSet<String>| {
        let mut found = false;
        let mut look = |part: &Expr| match &part.kind {
            Kind::Call { name, .. } => found |= MOVING.contains(&name.as_str()),
            Kind::Name { name, .. } => found |= names.contains(&name.to_lowercase()),
            _ => {}
        };
        // Names and functions are read in most formulas, so the text is looked at first.
        let text = formula.to_ascii_uppercase();
        if !names.is_empty() || MOVING.iter().any(|name| text.contains(name)) {
            _ = parse(formula).map(|read| read.each(&mut look));
        }
        found
    };
    let mut names = HashSet::new();
    // A name can use another, whichever comes first.
    for _ in 0..book.names.len() {
        let before = names.len();
        let more = book.names.iter().filter(|name| moves(&name.formula, &names));
        let more: Vec<String> = more.map(|name| name.name.to_lowercase()).collect();
        names.extend(more);
        if names.len() == before {
            break;
        }
    }
    let mut next: Vec<CellRef> = graph
        .formulas()
        .filter(|(_, formula)| moves(&formula.text, &names))
        .map(|(at, _)| at)
        .collect();
    let mut found: HashSet<CellRef> = next.iter().copied().collect();
    while let Some(at) = next.pop() {
        next.extend(after(at).into_iter().filter(|reader| found.insert(*reader)));
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_the_same_up_to_the_last_digits() {
        let number = CellValue::Number;
        let error = |error| CellValue::Error { error };
        assert!(is_same(&number(0.1 + 0.2), &number(0.3)));
        assert!(is_same(&number(0.0), &number(2.8e-14)));
        assert!(!is_same(&number(100.0), &number(100.001)));
        assert!(is_same(&CellValue::Text(String::new()), &CellValue::Blank));
        assert!(!is_same(&number(0.0), &CellValue::Blank));
        assert!(is_same(&error(ErrorCode::Value), &error(ErrorCode::Spill)));
        assert!(!is_same(&error(ErrorCode::Div0), &error(ErrorCode::Value)));
    }
}
