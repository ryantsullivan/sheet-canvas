//! Which rows of a table its filters let show, and the order that Excel puts values in.

use std::cmp::Ordering;

use crate::CellValue;
use crate::files::{FilterValue, InputValue, Op, PivotFilter};

/// What a filter compares with, and whether it is a day, which means all of it.
pub fn literal(value: &InputValue) -> (CellValue, bool) {
    match value {
        InputValue::Number(n) => (CellValue::Number(*n), false),
        InputValue::Bool(yes) => (CellValue::Bool(*yes), false),
        InputValue::Text(text) if text.is_empty() => (CellValue::Blank, false),
        InputValue::Text(text) => (CellValue::Text(text.clone()), false),
        InputValue::Date { date, .. } => (CellValue::Number(date.serial()), !date.has_time()),
    }
}

/// Numbers, then texts, then `FALSE` and `TRUE`, then errors, as Excel sorts them. Empty cells are last,
/// whichever way the others go.
pub fn compare(a: &CellValue, b: &CellValue) -> Ordering {
    let rank = |value: &CellValue| match value {
        CellValue::Number(_) => 0,
        CellValue::Text(_) => 1,
        CellValue::Bool(_) => 2,
        CellValue::Error { .. } => 3,
        CellValue::Blank => 4,
    };
    match (a, b) {
        (CellValue::Number(a), CellValue::Number(b)) => a.total_cmp(b),
        (CellValue::Text(a), CellValue::Text(b)) => a.to_lowercase().cmp(&b.to_lowercase()),
        (CellValue::Bool(a), CellValue::Bool(b)) => a.cmp(b),
        _ => rank(a).cmp(&rank(b)),
    }
}

/// Whether a filter lets a cell's row show. Nothing when the filter cannot be read.
pub fn passes(filter: &PivotFilter, value: &CellValue) -> Option<bool> {
    // A formula can only make a cell look empty.
    let value = match value {
        CellValue::Text(text) if text.is_empty() => &CellValue::Blank,
        value => value,
    };
    let seconds = |n: f64| (n * 86_400.0).round();
    let against = |with: &InputValue| {
        // A date with a time is right to the second.
        let timed = matches!(with, InputValue::Date { date, .. } if date.has_time());
        let (with, day) = literal(with);
        let order = match (value, &with) {
            (CellValue::Number(n), CellValue::Number(with)) if day => n.floor().total_cmp(with),
            (CellValue::Number(n), CellValue::Number(with)) if timed => {
                seconds(*n).total_cmp(&seconds(*with))
            }
            // An error is chosen by its text, such as `#N/A`.
            (CellValue::Error { error }, CellValue::Text(text)) => {
                return (*text == error.to_string()).then_some(Ordering::Equal);
            }
            _ => compare(value, &with),
        };
        // Things of different kinds are not equal, and have no order between them.
        (std::mem::discriminant(value) == std::mem::discriminant(&with)).then_some(order)
    };
    let one = |with: &FilterValue| match with {
        FilterValue::One(with) => Some(against(with)),
        _ => None,
    };
    if matches!(filter.op, Op::Equal | Op::NotEqual) {
        let equal = match &filter.value {
            FilterValue::One(with) => against(with) == Some(Ordering::Equal),
            FilterValue::List(all) => all.iter().any(|with| against(with) == Some(Ordering::Equal)),
            FilterValue::Cell { .. } => return None,
        };
        return Some(equal == (filter.op == Op::Equal));
    }
    let first = one(&filter.value)?;
    let is = |order: Option<Ordering>, not: Ordering| order.is_some_and(|order| order != not);
    Some(match filter.op {
        Op::Greater => first == Some(Ordering::Greater),
        Op::Less => first == Some(Ordering::Less),
        Op::GreaterOrEqual => is(first, Ordering::Less),
        Op::LessOrEqual => is(first, Ordering::Greater),
        Op::Between | Op::NotBetween => {
            let last = one(filter.to.as_ref()?)?;
            let inside = is(first, Ordering::Less) && is(last, Ordering::Greater);
            // What cannot be compared with the ends is neither between them nor outside.
            first.is_some() && last.is_some() && inside == (filter.op == Op::Between)
        }
        Op::Equal | Op::NotEqual => unreachable!("these came first"),
    })
}
