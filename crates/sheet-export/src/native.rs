//! Chooses the pivots that Excel can hold as PivotTables of its own.
//!
//! A PivotTable is out of date until it is refreshed, and it is no table that formulas can read by name.
//! So a pivot becomes one only when nothing in the workbook reads it, and when Excel would show the
//! same groups and the same numbers. Every other one keeps the way it had.

use std::collections::{BTreeSet, HashSet};

use sheet_model::calc::RangeRef;
use sheet_model::files::{Aggregate, ConditionalRule, Item, Period, Pivot, ValidationRule};
use sheet_model::reference::name_formula;
use sheet_model::{CellPos, CellRange, CellValue};
use sheet_trace::{Filled, Model};

use crate::book::{Book, Cell, ChartRange, PivotLabel, PivotShown, PivotTable, SeriesName, Table};
use crate::pivots::check_pivot;

/// What gives another number each time, or each day.
const RESTLESS: [&str; 5] = ["RAND(", "RANDBETWEEN(", "RANDARRAY(", "NOW(", "TODAY("];

/// Makes PivotTables of the pivots that can be, in a book that holds their cells and tables, and gives
/// back where those start, as the workbook writes it. Those with the ids in `chosen` were found to be
/// read by nothing already. Formulas made for other pivots since can look as if they did.
pub fn pivots(model: &Model, out: &mut Book, chosen: &BTreeSet<String>) -> HashSet<String> {
    let pivots = model.book.pivots.iter();
    let made = pivots.filter(|(id, pivot)| make(model, out, pivot, chosen.contains(*id)).is_ok());
    made.map(|(_, pivot)| pivot.at.clone()).collect()
}

fn make(model: &Model, out: &mut Book, pivot: &Pivot, is_chosen: bool) -> Result<(), &'static str> {
    let filled = model.result_named(&pivot.name).ok_or("it has no result")?;
    // Of two pivots with one name, the result is that of the first.
    let at = model.locate(&pivot.at, None).ok_or("it stands nowhere")?;
    if (at.sheet, at.range.start) != (filled.range.sheet, filled.range.range.start) {
        return Err("another pivot has its name");
    }
    let shown = filled.table.as_ref().filter(|_| !filled.cut).ok_or("it has no result")?;
    let is_source = |name: &str| name.eq_ignore_ascii_case(&pivot.source);
    // The pivot reads the linked source then, and the file would have the table by that name.
    if !is_chosen
        && model.book.data.values().any(|data| is_source(&data.name))
        && model.book.tables.values().any(|table| is_source(&table.name))
    {
        return Err("two things have the name of its source");
    }
    let table = plan(model, out, pivot, filled, &shown.columns)?;
    if !is_chosen && is_read(model, pivot, filled) || is_charted(out, filled) {
        return Err(
            "a formula, a name, a rule or a chart reads it, and a PivotTable follows its source only \
                    when it is refreshed",
        );
    }
    let index = filled.range.sheet as usize;
    // As a table it would stand in its own way.
    let has_name = |table: &Table| table.name.eq_ignore_ascii_case(&pivot.name);
    let is_own = |table: &Table| has_name(table) && table.range == filled.range.range;
    let mut others = (0..).zip(&out.sheets).flat_map(|(on, sheet)| {
        sheet.tables.iter().filter(move |table| on != index || !is_own(table))
    });
    if others.any(has_name) {
        return Err("a table has its name");
    }
    let sheet = &mut out.sheets[index];
    let own = sheet.tables.iter().position(is_own).map(|at| (at, sheet.tables.remove(at)));
    let mut why = check_pivot(out, index, &table);
    let sheet = &mut out.sheets[index];
    let start = table.range.start;
    if let Some(across) = table.across.as_ref().filter(|_| why.is_none()) {
        let above: Vec<CellPos> =
            (start.col..=table.range.end.col).map(|col| CellPos::new(start.row - 1, col)).collect();
        let is_free = |at: &CellPos| {
            let is_blank = |cell: &Cell| cell.formula.is_none() && cell.value == CellValue::Blank;
            sheet.cells.get(at).is_none_or(is_blank)
        };
        if above.iter().all(is_free) {
            // Excel puts the captions of the value and of the columns there.
            let first = start.col + table.rows.len() as u32;
            for (col, text) in [(start.col, &table.values[0].label), (first, &across.label)] {
                let header = sheet.cells.get(&CellPos::new(start.row, col));
                let style = header.map(|header| header.style.clone()).unwrap_or_default();
                let value = CellValue::Text(text.clone());
                let cell = Cell { value, style, ..Cell::default() };
                sheet.cells.insert(CellPos::new(start.row - 1, col), cell);
            }
        } else {
            why = Some("Excel needs a free row above it");
        }
    }
    if let Some(why) = why {
        if let Some((at, own)) = own {
            sheet.tables.insert(at, own);
        }
        return Err(why);
    }
    sheet.pivots.push(table);
    Ok(())
}

fn plan(
    model: &Model,
    out: &Book,
    pivot: &Pivot,
    filled: &Filled,
    headers: &[String],
) -> Result<PivotTable, &'static str> {
    if model.book.pivots.values().any(|other| other.name.eq_ignore_ascii_case(&pivot.source)) {
        return Err("its source is a pivot");
    }
    if !pivot.filters.is_empty() {
        return Err("it has filters");
    }
    if pivot.top.is_some() {
        return Err("Excel has no row for all the others");
    }
    let days = |by: Option<Period>| matches!(by, None | Some(Period::Day));
    if !pivot.rows.iter().chain(&pivot.columns).all(|field| days(field.by)) {
        return Err("Excel groups dates into periods in another way");
    }
    if pivot.columns.len() > 1 {
        return Err("Excel lays out its columns in another way");
    }
    let is_source = |table: &&Table| table.name.eq_ignore_ascii_case(&pivot.source);
    let (sheet, source) = out
        .sheets
        .iter()
        .find_map(|sheet| Some((sheet, sheet.tables.iter().find(is_source)?)))
        .ok_or("its source is not a table in the file")?;
    let is_restless = |text: &str| {
        let text = text.to_uppercase();
        RESTLESS.iter().any(|call| text.contains(call))
    };
    let range = source.range;
    let mut within = sheet.cells.iter().filter(|(at, _)| range.contains(**at));
    if within.any(|(_, cell)| cell.formula.is_some())
        && (model.graph.formulas().any(|(_, formula)| is_restless(&formula.text))
            || model.book.workbook.names.iter().any(|name| is_restless(&name.refers_to)))
    {
        return Err("its source can change with the day or at random");
    }
    let place = |name: &str| {
        let found = source.columns.iter().position(|column| column == name);
        let is_it = |column: &String| column.to_lowercase() == name.to_lowercase();
        found
            .or_else(|| source.columns.iter().position(is_it))
            .ok_or("its source has no such column")
    };
    // Excel counts what is in a column, so the rows are counted by one that every row has.
    let full = || {
        let rows = range.start.row + 1..=range.end.row - u32::from(source.totals);
        let is_full = |i: &usize| {
            rows.clone().all(|row| {
                let cell = sheet.cells.get(&CellPos::new(row, range.start.col + *i as u32));
                cell.is_some_and(|cell| match &cell.value {
                    CellValue::Number(_) | CellValue::Bool(_) => true,
                    CellValue::Text(text) => !text.is_empty(),
                    CellValue::Blank | CellValue::Error { .. } => false,
                })
            })
        };
        (0..source.columns.len())
            .find(is_full)
            .ok_or("no column of its source is full in every row")
    };
    let labels = pivot.rows.len();
    let header = |i: usize| headers.get(i).cloned().ok_or("it has no result");
    let field = |(i, field): (usize, &sheet_model::files::PivotField)| {
        Ok(PivotLabel { column: place(&field.column)?, label: header(i)? })
    };
    let rows = pivot.rows.iter().enumerate().map(field).collect::<Result<_, _>>()?;
    let across = match pivot.columns.first() {
        Some(field) => Some(PivotLabel {
            column: place(&field.column)?,
            label: field.label.clone().unwrap_or_else(|| field.column.clone()),
        }),
        None => None,
    };
    let mut values = Vec::new();
    for (i, value) in pivot.values.iter().enumerate() {
        let column = match &value.column {
            Some(name) => place(name)?,
            None => full()?,
        };
        let label = match (&across, &value.label) {
            (None, _) => header(labels + i)?,
            (Some(_), Some(label)) => label.clone(),
            (Some(_), None) => named(value.how, value.column.as_deref()),
        };
        values.push(PivotShown { column, how: value.how, label });
    }
    let sort = match &pivot.sort {
        None => None,
        Some(sort) => {
            let by = sort.by.to_lowercase();
            let at = values.iter().position(|value| value.label.to_lowercase() == by);
            Some((at.ok_or("it is sorted by a value that it does not have")?, sort.descending))
        }
    };
    Ok(PivotTable {
        name: pivot.name.clone(),
        source: source.name.clone(),
        range: filled.range.range,
        rows,
        across,
        values,
        totals: pivot.totals,
        sort,
    })
}

/// What a value without a label is called. With columns, the canvas shows it nowhere.
fn named(how: Aggregate, column: Option<&str>) -> String {
    let Some(name) = column else { return "Rows".into() };
    match how {
        Aggregate::Sum => name.into(),
        Aggregate::Count => format!("Count of {name}"),
        Aggregate::Distinct => format!("Distinct count of {name}"),
        Aggregate::Average => format!("Average of {name}"),
        Aggregate::Min => format!("Min of {name}"),
        Aggregate::Max => format!("Max of {name}"),
        Aggregate::Share => format!("Share of {name}"),
    }
}

/// Whether a chart shows its cells. The rows of a PivotTable move when it is refreshed, and the chart would
/// go on reading the old ones.
fn is_charted(out: &Book, filled: &Filled) -> bool {
    let on = &out.sheets[filled.range.sheet as usize].name;
    let is_in = |at: &ChartRange| at.sheet == *on && at.range.overlaps(&filled.range.range);
    let mut series =
        out.sheets.iter().flat_map(|sheet| &sheet.charts).flat_map(|chart| &chart.series);
    series.any(|series| {
        is_in(&series.values)
            || series.categories.as_ref().is_some_and(is_in)
            || matches!(&series.name, SeriesName::Cell(at) if is_in(at))
    })
}

/// Whether `name` stands in `text` as a word of its own, and not as a column of some table.
fn mentions(text: &str, name: &str) -> bool {
    let is_word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '.');
    text.match_indices(name).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + name.len()..].chars().next();
        !before.is_some_and(|c| is_word(c) || c == '[') && !after.is_some_and(is_word)
    })
}

/// Whether anything reads the pivot, by its name or by its cells. A formula that picks its cells as it
/// runs could.
fn is_read(model: &Model, pivot: &Pivot, filled: &Filled) -> bool {
    let CellRange { start, end } = filled.range.range;
    // With columns, Excel fills the row above as well.
    let start = CellPos::new(start.row.saturating_sub(1).max(1), start.col);
    let around = RangeRef { range: CellRange { start, end }, ..filled.range };
    let name = pivot.name.to_lowercase();
    let says = |text: &str| mentions(&text.to_lowercase(), &name);
    let mut formulas = model.graph.formulas();
    if !model.graph.readers(around).is_empty()
        || formulas.any(|(_, formula)| formula.dynamic || says(&formula.text))
        || model.book.workbook.names.iter().any(|one| {
            let text = name_formula(&one.refers_to);
            let at = model.named(one);
            says(&text)
                || at.is_some_and(|at| at.sheet == around.sheet && at.range.overlaps(&around.range))
        })
    {
        return true;
    }
    // A rule can read its cells, which it goes on doing. It cannot read them by the name.
    model.book.sheets.values().any(|sheet| {
        let settings = &sheet.settings;
        let accepts = settings.validation.iter().filter_map(Item::known);
        let looks = settings.conditional.iter().filter_map(Item::known);
        let mut accepts = accepts.map(|item| match &item.rule {
            ValidationRule::List { source, .. } => source.as_deref().is_some_and(says),
            ValidationRule::Checkbox {} => false,
            ValidationRule::Formula { formula } => says(formula),
            ValidationRule::Integer(when)
            | ValidationRule::Decimal(when)
            | ValidationRule::Date(when)
            | ValidationRule::TextLength(when) => says(&format!("{when:?}")),
        });
        let mut looks = looks.map(|item| match &item.rule {
            ConditionalRule::Cell { when, .. } => says(&format!("{when:?}")),
            ConditionalRule::Formula { formula, .. } => says(formula),
            _ => false,
        });
        accepts.any(|is| is) || looks.any(|is| is)
    })
}

#[cfg(test)]
mod tests {
    use super::mentions;

    #[test]
    fn a_name_is_found_as_a_word() {
        for text in ["=sum(sales[trips])", "=rows(sales)", "=indirect(\"sales[trips]\")", "sales"] {
            assert!(mentions(text, "sales"), "{text}");
        }
        for text in ["=sum(trips[sales])", "=sum(sales2027)", "=net_sales*2"] {
            assert!(!mentions(text, "sales"), "{text}");
        }
    }
}
