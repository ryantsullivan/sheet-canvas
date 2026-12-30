//! How one number is made: its formula with the values in it, the cells it reads, the inputs it rests
//! on and the outputs it feeds. Every figure comes with the cell it was read from.

use serde::Serialize;
use sheet_model::calc::CellRef;
use sheet_model::cells::Content;
use sheet_model::{CellRange, CellValue, Role};

use crate::cause;
use crate::fix::{self, Fix};
use crate::graph::{PLACE_ONLY, whole};
use crate::model::{Cited, Filled, Model, plain, reach, rectangles};
use crate::parse::{Expr, Kind, Op, parse};

/// How many cells the way back to the inputs, or on to the outputs, may go through.
const MOST_CELLS: usize = 100_000;
/// How many inputs are named.
const MOST_INPUTS: usize = 40;
/// How many cells of a range are written out where its values stand in a formula.
const MOST_VALUES: usize = 6;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Explanation {
    pub cell: Cited,
    pub kind: Origin,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub formula: Option<String>,
    /// The formula with the values it read in place of its references.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub with_values: Option<String>,
    /// What the formula reads, in its order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub reads: Vec<Cited>,
    /// The typed values it rests on in the end, nearest first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub inputs: Vec<Input>,
    /// How many more ranges of inputs there are than are named.
    #[serde(skip_serializing_if = "is_zero")]
    pub more_inputs: usize,
    /// For an input, where the workbook says it comes from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorFrom>,
    /// How many formulas read it directly.
    pub read_by: usize,
    /// The outputs that change with it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub feeds: Vec<Cited>,
    /// How many more ranges of outputs there are than are named.
    #[serde(skip_serializing_if = "is_zero")]
    pub more_feeds: usize,
    /// What to know before relying on this explanation.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// What makes the value of a cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    Formula,
    /// A value that someone typed.
    Typed,
    /// An array formula in another cell filled it.
    Filled,
    /// A linked source or a pivot shows it.
    Result,
    Blank,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Input {
    #[serde(flatten)]
    pub cited: Cited,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

/// Where the error a cell shows began.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ErrorFrom {
    /// The cell itself, for what else is known about it.
    #[serde(skip)]
    pub at: CellRef,
    #[serde(flatten)]
    pub cited: Cited,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub formula: Option<String>,
    pub why: String,
    /// What to do about it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fix: Option<Fix>,
}

pub fn explain(model: &Model, at: CellRef) -> Explanation {
    let graph = &model.graph;
    let formula = graph.formula(at);
    let result = model.result(at);
    let kind = match model.line(at).map(|line| &line.content) {
        Some(Content::Blank) | None if result.is_some() => Origin::Blank,
        Some(_) if result.is_some() => Origin::Result,
        Some(Content::Formula(_)) => Origin::Formula,
        Some(Content::Blank) | None if model.value(at) == CellValue::Blank => Origin::Blank,
        Some(Content::Blank) | None => Origin::Filled,
        Some(_) => Origin::Typed,
    };
    let mut notes = Vec::new();
    let reads = formula.map(|f| &f.reads[..]).unwrap_or_default();
    let error = cause::error(model, at).map(|_| {
        let from = cause::origin(model, at);
        ErrorFrom {
            at: from,
            cited: model.cite_cell(from),
            formula: graph.formula(from).map(|f| f.text.clone()),
            why: cause::why(model, from),
            fix: fix::fix(model, from),
        }
    });
    if let Some(formula) = formula {
        if formula.dynamic {
            notes.push("The formula also picks cells while it calculates, so it can read more than is listed here.".into());
        }
        let (known, unknown): (Vec<_>, Vec<_>) =
            formula.unknown.iter().partition(|name| cause::let_down(model, name).is_some());
        notes.extend(known.into_iter().filter_map(|name| cause::let_down(model, name)));
        if !unknown.is_empty() {
            let unknown = unknown.into_iter().cloned().collect::<Vec<_>>().join(", ");
            notes.push(format!("The formula uses {unknown}, which this workbook does not have."));
        }
    }
    // What fills this cell, when it has no content of its own.
    let from = model.filled_by(at).unwrap_or(at);
    if kind == Origin::Filled {
        let by = match from == at {
            true => "An array formula in another cell".to_string(),
            false => format!("The array formula in {}", graph.cell_address(from)),
        };
        notes.push(format!("{by} fills this one, and its value comes from there."));
    }
    if let Some(filled) = result {
        notes.push(format!("The {} fills this cell. It reads {}.", filled.by, filled.from));
    }
    let behind = inputs(model, from);
    for filled in &behind.results {
        notes.push(format!(
            "The {} is behind this number. It reads {}, which is not followed further.",
            filled.by, filled.from
        ));
    }
    if !behind.complete {
        notes.push(
            "So many cells lie behind this number that only the nearest were followed.".into(),
        );
    }
    if let Some(dynamic) = behind.dynamic.filter(|dynamic| *dynamic != at) {
        notes.push(format!(
            "{} is behind this number and picks cells while it calculates, so there can be more inputs than are listed here.",
            graph.cell_address(dynamic)
        ));
    }
    let (feeds, more_feeds, complete) = feeds(model, at);
    if !complete {
        notes.push(
            "So many cells use this number that only the nearest were followed on to outputs."
                .into(),
        );
    }
    if reads.iter().any(|read| graph.is_unknown(read.range)) {
        notes.push("Some of the cells it reads are in a fill run that is too long to use.".into());
    }
    Explanation {
        cell: model.cite_cell(at),
        kind,
        formula: formula.map(|f| f.text.clone()),
        with_values: formula.and_then(|f| with_values(model, &f.text, at)),
        reads: reads.iter().map(|read| model.cite(read.range)).collect(),
        inputs: behind.inputs,
        more_inputs: behind.more,
        source: (kind == Origin::Typed).then(|| model.source(at)).flatten(),
        error,
        read_by: graph.readers(whole(at)).len(),
        feeds,
        more_feeds,
        notes,
    }
}

/// The typed values behind a formula, nearest first and side by side ones together.
#[derive(Default)]
struct Behind {
    inputs: Vec<Input>,
    /// How many more there are.
    more: usize,
    /// Whether every way back was followed.
    complete: bool,
    /// The nearest formula that picks its cells while it calculates.
    dynamic: Option<CellRef>,
    /// The linked sources and pivots among them.
    results: Vec<Filled>,
}

fn inputs(model: &Model, at: CellRef) -> Behind {
    let graph = &model.graph;
    if graph.formula(at).is_none() {
        return Behind { complete: true, ..Behind::default() };
    }
    let mut dynamic = None;
    let (found, complete) = reach(&[at], MOST_CELLS, |cell, next| {
        if graph.formula(cell).is_some_and(|f| f.dynamic) {
            dynamic = dynamic.or(Some(cell));
        }
        model.uses(cell).for_each(next);
    });
    let mut results: Vec<Filled> = Vec::new();
    for filled in found.iter().filter_map(|cell| model.result(*cell)) {
        if results.iter().all(|known| known.range != filled.range) {
            results.push(filled.clone());
        }
    }
    let is_input = |cell: &CellRef| {
        if model.result(*cell).is_some() {
            return false;
        }
        let Some(line) = model.line(*cell) else { return false };
        let is_name = matches!(line.role, Some(Role::Label | Role::Header));
        match line.content {
            Content::Formula(_) | Content::Blank => false,
            Content::Text(_) => line.role == Some(Role::Input),
            _ => !is_name,
        }
    };
    let typed: Vec<CellRef> = found.into_iter().filter(is_input).collect();
    let distance = |range: &sheet_model::calc::RangeRef| {
        let inside = |cell: &&CellRef| cell.sheet == range.sheet && range.range.contains(cell.cell);
        typed.iter().position(|cell| inside(&cell))
    };
    let mut ranges = rectangles(typed.iter().map(|&cell| (cell, model.kinship(cell))));
    if ranges.len() <= 1_000 {
        ranges.sort_by_cached_key(distance);
    }
    let more = ranges.len().saturating_sub(MOST_INPUTS);
    ranges.truncate(MOST_INPUTS);
    let named = ranges.into_iter().map(|range| Input {
        cited: model.cite(range),
        source: (range.range.start == range.range.end)
            .then(|| model.source(CellRef { sheet: range.sheet, cell: range.range.start }))
            .flatten(),
    });
    Behind { inputs: named.collect(), more, complete, dynamic, results }
}

/// The watched outputs that change with a cell. In a workbook that watches none, those with the role.
/// Also how many more there are, and whether every way on was followed.
fn feeds(model: &Model, at: CellRef) -> (Vec<Cited>, usize, bool) {
    let (found, complete) = reach(&[at], MOST_CELLS, |cell, next| {
        model.used_by(cell).into_iter().for_each(next);
    });
    let watched = model.watched();
    if watched.is_empty() {
        let outputs = found[1..].iter().filter(|cell| model.role(**cell) == Some(Role::Output));
        let outputs = rectangles(outputs.map(|&cell| (cell, model.kinship(cell))));
        let more = outputs.len().saturating_sub(MOST_INPUTS);
        let named = outputs.into_iter().take(MOST_INPUTS).map(|range| model.cite(range));
        return (named.collect(), more, complete);
    }
    let changes = |range: &&sheet_model::calc::RangeRef| {
        found[1..].iter().any(|c| c.sheet == range.sheet && range.range.contains(c.cell))
    };
    (watched.iter().filter(changes).map(|&range| model.cite(range)).collect(), 0, complete)
}

/// The formula with its references replaced by what they hold. Long ranges stay as they are.
fn with_values(model: &Model, text: &str, at: CellRef) -> Option<String> {
    let expr = parse(text).ok()?;
    let mut has_variables = false;
    expr.each(&mut |part| {
        has_variables |=
            matches!(&part.kind, Kind::Call { name, .. } if name == "LET" || name == "LAMBDA");
    });
    let mut out = String::new();
    let mut done = 0;
    let mut changed = false;
    replace(model, &expr, at, has_variables, &mut |part, value| {
        out.push_str(&text[done..part.span.start]);
        out.push_str(&value);
        done = part.span.end;
        changed = true;
    });
    out.push_str(&text[done..]);
    changed.then_some(out)
}

fn replace(
    model: &Model,
    expr: &Expr,
    at: CellRef,
    has_variables: bool,
    put: &mut dyn FnMut(&Expr, String),
) {
    match &expr.kind {
        // A name there may be a variable.
        Kind::Name { .. } if has_variables => return,
        Kind::Call { name, .. } if PLACE_ONLY.contains(&name.as_str()) => return,
        _ => {}
    }
    let Some(range) = model.graph.range(expr, at) else {
        // These use a cell as a place, and its value there would read as nonsense.
        let skip = match &expr.kind {
            Kind::Binary(Op::Range, ..) | Kind::Spill(_) => return,
            Kind::Call { name, .. } if name == "OFFSET" => 1,
            _ => 0,
        };
        for child in expr.children().into_iter().skip(skip) {
            replace(model, child, at, has_variables, put);
        }
        return;
    };
    let value = |cell| match model.value(CellRef { sheet: range.sheet, cell }) {
        CellValue::Text(text) => format!("\"{}\"", text.replace('"', "\"\"")),
        CellValue::Blank => "blank".to_string(),
        value => plain(&value),
    };
    let CellRange { start, end } = range.range;
    let size = u64::from(range.range.rows()) * u64::from(range.range.cols());
    if start == end {
        put(expr, value(start));
    } else if size <= MOST_VALUES as u64 {
        let values: Vec<String> = range.range.cells().map(value).collect();
        put(expr, format!("{{{}}}", values.join(", ")));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{at, bike_share, book, model};

    fn addresses(cited: &[Cited]) -> Vec<&str> {
        cited.iter().map(|c| c.address.as_str()).collect()
    }

    #[test]
    fn an_output_is_explained_back_to_its_inputs() {
        let book = bike_share();
        let model = model(&book);
        let found = explain(&model, at(&model, "Plan!C4"));
        assert_eq!(found.kind, Origin::Formula);
        assert_eq!(found.cell.label.as_deref(), Some("Revenue"));
        assert_eq!(found.cell.column.as_deref(), Some("2028"));
        assert_eq!(found.cell.shows, ["$1,524,600"]);
        assert_eq!(found.formula.as_deref(), Some("=C3*RevenuePerRide"));
        assert_eq!(found.with_values.as_deref(), Some("=635250*2.4"));
        assert_eq!(addresses(&found.reads), ["Plan!C3", "Inputs!B5"]);
        assert_eq!(found.reads[1].name.as_deref(), Some("RevenuePerRide"));

        let inputs: Vec<_> = found.inputs.iter().map(|i| i.cited.address.as_str()).collect();
        assert_eq!(inputs, ["Inputs!B5", "Inputs!B4", "Inputs!B8", "Inputs!B3", "Inputs!B2"]);
        assert_eq!(found.inputs[0].source.as_deref(), Some("Fare table"));
        assert_eq!(found.inputs[1].cited.label.as_deref(), Some("Rides per bike per day"));
        assert_eq!(addresses(&found.feeds), ["Summary!B2"]);
        assert_eq!((found.read_by, found.error, found.notes.len()), (2, None, 0));
    }

    #[test]
    fn ranges_show_their_values() {
        let book = bike_share();
        let model = model(&book);
        let total = explain(&model, at(&model, "TotalProfit"));
        assert_eq!(total.with_values.as_deref(), Some("=SUM({168800, 412100, 655400})"));
        assert_eq!(total.reads[0].address, "Plan!B8:D8");
        assert_eq!(total.reads[0].label.as_deref(), Some("Operating profit"));
        assert_eq!(total.reads[0].shows, ["$168,800", "$412,100", "$655,400"]);
        let check = explain(&model, at(&model, "Summary!B5"));
        assert_eq!(check.with_values.as_deref(), Some("=SUM({160, 90, 80, 70})=400"));
        // The table's figures go together, and the named input stands alone.
        let inputs: Vec<_> = check.inputs.iter().map(|i| i.cited.address.as_str()).collect();
        assert_eq!(inputs, ["Stations!B2:B5", "Inputs!B2"]);
    }

    #[test]
    fn an_input_says_where_it_comes_from_and_what_it_feeds() {
        let book = bike_share();
        let model = model(&book);
        let found = explain(&model, at(&model, "RidesPerBikeDay"));
        assert_eq!(found.kind, Origin::Typed);
        assert_eq!(found.source.as_deref(), Some("Assumed, needs a source"));
        assert_eq!(addresses(&found.feeds), ["Summary!B2", "Summary!B3", "Plan!D8"]);
        assert_eq!((found.formula, found.read_by), (None, 3));
        assert_eq!(explain(&model, at(&model, "Plan!F20")).kind, Origin::Blank);
    }

    #[test]
    fn an_error_is_followed_to_where_it_began() {
        let book = book(
            &[(
                "Plan",
                "A1   \"Bikes\"\nB1   0\nA2   \"Rides\"\nB2   =100/B1\nB3   =B2*2\nB4   =SUM(B2:B3)\n\
                 B6   =Missing+1\nB7   =A1*2\nB8   =B1+#REF!\nB9   =IF(B1=0,NA(),1)\nB11  =IF(B1=1,NA(),B1+#N/A)\nB10   =SUM(",
            )],
            &[],
        );
        let model = model(&book);
        let of = |a1: &str| explain(&model, at(&model, a1)).error.unwrap();
        let found = of("Plan!B4");
        assert_eq!(found.cited.address, "Plan!B2");
        assert_eq!(found.formula.as_deref(), Some("=100/B1"));
        assert_eq!(found.why, "It divides by Plan!B1 (Bikes), which is 0.");
        for (cell, why) in [
            ("Plan!B6", "Nothing in this workbook is called Missing."),
            ("Plan!B7", "It calculates with Plan!A1, which holds the text \"Bikes\"."),
            ("Plan!B8", "It read cells that have been deleted."),
            ("Plan!B9", "The formula says with NA() that there is no value here."),
            ("Plan!B11", "It looks for something that is not there."),
            ("Plan!B10", "The formula ends where a value should follow."),
        ] {
            assert_eq!(of(cell).why, why);
        }
    }

    #[test]
    fn places_stay_as_they_are_written() {
        let rows = "A1   5\nA2   6\nB1   =SUM(A1:INDEX(A:A,2))\nB2   =SUM(A1#)\nB3   =OFFSET(A1,A2,0)\nC1   =B3*2";
        let book = book(&[("Plan", rows)], &[]);
        let model = model(&book);
        let shown = |cell| explain(&model, at(&model, cell)).with_values;
        assert_eq!(shown("Plan!B1"), None);
        assert_eq!(shown("Plan!B2"), None);
        assert_eq!(shown("Plan!B3").unwrap(), "=OFFSET(A1,6,0)");
        let notes = explain(&model, at(&model, "Plan!C1")).notes;
        assert!(notes[0].starts_with("Plan!B3 is behind this number"), "{notes:?}");
    }

    #[test]
    fn a_filled_cell_goes_back_through_its_array() {
        let book = book(&[("Plan", "A1   3\nB1   =SORT(A1:A2)\nC1   =B2*2\nA2   4")], &[]);
        let kit = sheet_kit::SheetKit::neutral();
        let model = Model::new(&book, &kit, |at| match (at.cell.col, at.cell.row) {
            (col, row) if col == 3 && row > 1 || row > 2 || col > 3 => CellValue::Blank,
            _ => CellValue::Number(4.0),
        });
        for cell in ["Plan!B2", "Plan!C1"] {
            let found = explain(&model, at(&model, cell));
            let inputs: Vec<_> = found.inputs.iter().map(|i| i.cited.address.as_str()).collect();
            assert_eq!(inputs, ["Plan!A1:A2"], "{cell}");
        }
        let found = explain(&model, at(&model, "Plan!B2"));
        assert_eq!(found.kind, Origin::Filled);
        assert!(found.notes[0].starts_with("The array formula in Plan!B1 fills this one"));
        let what = crate::Find {
            text: "4",
            values: true,
            formulas: false,
            names: false,
            sheet: None,
            limit: 50,
        };
        let found = crate::find(&model, what);
        assert!(found.matches.iter().any(|m| m.cited.address == "Plan!B2"));
    }

    #[test]
    fn a_source_belongs_to_the_name_on_its_sheet() {
        let mut book = book(&[("North", "A1   5  @input"), ("South", "A1   6  @input")], &[]);
        let ids: Vec<String> = book.sheet_order().into_iter().map(str::to_string).collect();
        book.workbook.names = serde_json::from_value(serde_json::json!([
            { "name": "Rate", "ref": "North!$A$1", "sheet": ids[0], "note": "Bank quote" },
            { "name": "Rate", "ref": "South!$A$1", "sheet": ids[1] },
        ]))
        .unwrap();
        let model = model(&book);
        assert_eq!(model.source(at(&model, "North!A1")).as_deref(), Some("Bank quote"));
        assert_eq!(model.source(at(&model, "South!A1")), None);
        assert!(model.locate("Rate", None).is_some());
    }
}
