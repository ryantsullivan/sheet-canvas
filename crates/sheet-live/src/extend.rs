//! What Excel does by itself when a list gets longer: a total takes in what is typed right after its
//! list, and a new row of a table gets the formulas of its columns.

use std::collections::BTreeSet;

use sheet_model::cells::{CellLine, Content};
use sheet_model::formula::{relocate, shift};
use sheet_model::{CellPos, CellRange, MAX_COLS, MAX_ROWS};
use sheet_trace::parse::{Area, Kind, parse};

use crate::filter;
use crate::page::{Axis, gone, tables};
use crate::session::{Draft, Refused};

/// Functions that stand at the end of a list and go over all of it.
const TOTALS: [&str; 7] = ["SUM", "AVERAGE", "MIN", "MAX", "COUNT", "COUNTA", "SUBTOTAL"];
/// How many empty cells there can be between what is typed and the total, for more to come.
const MOST_EMPTY: u32 = 10;
/// How many typed cells are looked at.
const MOST_TYPED: usize = 200;

/// The typed cells that nothing was in. Only these can make a list longer.
pub(crate) fn empty(
    draft: &mut Draft,
    id: &str,
    typed: impl Iterator<Item = CellPos>,
) -> Result<Vec<CellPos>, Refused> {
    let typed: Vec<CellPos> = typed.take(MOST_TYPED + 1).collect();
    if typed.len() > MOST_TYPED {
        return Ok(Vec::new());
    }
    let sheet = draft.sheet(id).ok_or_else(gone)?;
    let is_empty = |pos: &CellPos| sheet.at(*pos).is_none_or(|line| line.content == Content::Blank);
    let mut typed: Vec<CellPos> = typed.into_iter().filter(is_empty).collect();
    typed.sort_unstable();
    Ok(typed)
}

/// Has the total under a list, or beside it, take in what was typed right after the list. `new` has the
/// cells that were empty before, in order.
pub(crate) fn totals(draft: &mut Draft, id: &str, new: &[CellPos]) -> Result<(), Refused> {
    let name = draft.session().sheet_name(id).to_lowercase();
    let sheet = draft.sheet(id).ok_or_else(gone)?;
    let counts = |pos: &CellPos| {
        sheet.at(*pos).is_some_and(|line| match &line.content {
            Content::Number(_) | Content::Date(_) => true,
            // One that adds up a list is a total itself.
            Content::Formula(formula) => !formula.contains(':'),
            _ => false,
        })
    };
    let items: BTreeSet<CellPos> = new.iter().copied().filter(counts).collect();
    // From the first on, so that each is right after the list once those before it are in.
    for pos in &items {
        for axis in [Axis::Row, Axis::Col] {
            let along = |by: u32| match axis {
                Axis::Row => CellPos::new(pos.row + by, pos.col),
                Axis::Col => CellPos::new(pos.row, pos.col + by),
            };
            let is_on = |at: &CellPos| at.row <= MAX_ROWS && at.col <= MAX_COLS;
            // Those that came with it are more of the list, and not what comes after it.
            let ahead = (1..).map(along).take_while(is_on).filter(|at| !items.contains(at));
            let next = ahead.take(MOST_EMPTY as usize + 1).find_map(|at| {
                let line = sheet.at(at).filter(|line| line.content != Content::Blank)?;
                Some((at, line))
            });
            let Some((at, line)) = next else { continue };
            let Content::Formula(formula) = &line.content else { continue };
            if new.contains(&at) {
                continue;
            }
            let longer = longer(formula, axis, *pos, &name);
            if longer != *formula {
                sheet.put(
                    at,
                    Some(CellLine { content: Content::Formula(longer), fill: None, ..line }),
                );
            }
        }
    }
    Ok(())
}

/// The formula of a total with the cell after its list in it.
fn longer(formula: &str, axis: Axis, new: CellPos, name: &str) -> String {
    let Ok(expr) = parse(formula) else { return formula.to_string() };
    let mut lists: Vec<CellRange> = Vec::new();
    expr.each(&mut |part| {
        let Kind::Call { name, args } = &part.kind else { return };
        if !TOTALS.contains(&name.as_str()) {
            return;
        }
        lists.extend(args.iter().filter_map(|arg| match &arg.kind {
            Kind::Area(area) if area.sheets.is_none() => Some(area.range()),
            _ => None,
        }));
    });
    lists.retain(|CellRange { start, end }| match axis {
        Axis::Row => {
            (start.col, end.col) == (new.col, new.col)
                && start.row < end.row
                && end.row + 1 == new.row
        }
        Axis::Col => {
            (start.row, end.row) == (new.row, new.row)
                && start.col < end.col
                && end.col + 1 == new.col
        }
    });
    // One that the formula reads by itself, as in `=SUM(B2:B4)-B5`, would count twice.
    let is_here = |area: &Area| {
        area.sheets.as_ref().is_none_or(|on| on.last.is_some() || on.first.to_lowercase() == name)
    };
    let mut is_read = false;
    expr.each(&mut |part| {
        is_read |=
            matches!(&part.kind, Kind::Area(area) if is_here(area) && area.range().contains(new));
    });
    if lists.is_empty() || is_read {
        return formula.to_string();
    }
    relocate(formula, |sheet, range| {
        let is_it = sheet.is_none() && lists.contains(&range);
        Some(if is_it { CellRange::new(range.start, new) } else { range })
    })
}

/// Gives the whole column of a table the first formula that is typed in it, as Excel does. The rest of
/// the column has to be empty.
pub(crate) fn column(draft: &mut Draft, id: &str, new: &[CellPos]) -> Result<(), Refused> {
    let &[at] = new else { return Ok(()) };
    let found = tables(draft, id).into_iter().map(|own| filter::data(own.range, own.totals));
    let Some(data) = found.into_iter().find(|data| data.contains(at)) else { return Ok(()) };
    let sheet = draft.sheet(id).ok_or_else(gone)?;
    let Some(line) = sheet.at(at) else { return Ok(()) };
    let Content::Formula(formula) = &line.content else { return Ok(()) };
    let whole =
        CellRange::new(CellPos::new(data.start.row, at.col), CellPos::new(data.end.row, at.col));
    let is_free = |(range, line): (CellRange, &CellLine)| {
        range == CellRange::cell(at) || line.content == Content::Blank
    };
    if !sheet.pieces(whole).into_iter().all(|(range, line)| is_free((range, &line))) {
        return Ok(());
    }
    for row in (data.start.row..=data.end.row).filter(|row| *row != at.row) {
        let pos = CellPos::new(row, at.col);
        let had = sheet.at(pos).unwrap_or_else(|| CellLine::new(Content::Blank));
        let content = Content::Formula(shift(formula, i64::from(row) - i64::from(at.row), 0));
        let format = had.format.clone().or_else(|| line.format.clone());
        sheet.put(pos, Some(CellLine { content, format, ..had }));
    }
    Ok(())
}

/// Gives new rows inside a table the formulas of the columns that have the same one in every other row.
pub(crate) fn calculated(draft: &mut Draft, id: &str, at: u32, count: u32) -> Result<(), Refused> {
    let last = at.saturating_add(count - 1);
    // Tables side by side share the rows.
    let found = tables(draft, id).into_iter().filter(|table| {
        let data = filter::data(table.range, table.totals);
        data.start.row <= at && last <= data.end.row
    });
    let parts: Vec<_> = found.map(|table| filter::data(table.range, table.totals)).collect();
    let sheet = draft.sheet(id).ok_or_else(gone)?;
    for (data, col) in
        parts.iter().flat_map(|data| (data.start.col..=data.end.col).map(move |col| (data, col)))
    {
        let part = |from: u32, to: u32| {
            (from <= to).then(|| CellRange::new(CellPos::new(from, col), CellPos::new(to, col)))
        };
        let others = [part(data.start.row, at - 1), part(last + 1, data.end.row)];
        let (mut one, mut same, mut rows) = (None, true, 0);
        for (at, line) in others.into_iter().flatten().flat_map(|range| sheet.pieces(range)) {
            let Content::Formula(formula) = &line.content else {
                same = false;
                break;
            };
            // As the first row of the table would have it.
            let formula = shift(formula, i64::from(data.start.row) - i64::from(at.start.row), 0);
            same = one.get_or_insert_with(|| formula.clone()) == &formula;
            rows += at.rows();
            if !same {
                break;
            }
        }
        let Some(one) = one.filter(|_| same && rows == data.rows() - count) else { continue };
        for row in at..=last {
            let pos = CellPos::new(row, col);
            let had = sheet.at(pos).unwrap_or_else(|| CellLine::new(Content::Blank));
            let formula = shift(&one, i64::from(row) - i64::from(data.start.row), 0);
            sheet.put(pos, Some(CellLine { content: Content::Formula(formula), ..had }));
        }
    }
    Ok(())
}
