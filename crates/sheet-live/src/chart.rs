//! The values behind a chart, read from the open workbook for `sheet-chart` to draw.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;
use sheet_chart::waterfall::{self, Value as Step};
use sheet_chart::{Category, ChartData, Drawing, Frame, Look, SeriesData};
use sheet_kit::Theme;
use sheet_model::cells::Content;
use sheet_model::files::{Chart, ChartKind, Series, SeriesName};
use sheet_model::formula::{escaped_column, unescaped_column};
use sheet_model::{CellPos, CellRange, CellValue, Role};

use crate::blocks::Block;
use crate::session::{Refused, Session, hidden_rows};
use crate::target::{self, Target};

/// The most cells one text can name: a whole column.
const MOST: u64 = 1_048_576;

/// A chart of the workbook by its id, as its file has it.
pub fn spec(session: &Session, id: &str) -> Result<Chart, Refused> {
    let file = session.files().parts.get(&format!("charts/{id}.json"));
    let file = file.ok_or_else(|| Refused(format!("There is no chart `{id}`.")))?;
    serde_json::from_value(file.clone())
        .map_err(|e| Refused(format!("The chart `{id}` cannot be read: {e}.")))
}

/// A chart of the workbook as a picture, with what is wrong with the cells it names among its notes.
pub fn picture(
    session: &Session,
    id: &str,
    theme: Theme,
    frame: Frame,
) -> Result<Drawing, Refused> {
    let spec = spec(session, id)?;
    let (data, mut problems) = data(session, &spec);
    // A file that is gone is the same trouble for each of its series.
    problems.dedup();
    let mut drawing = sheet_chart::draw(&spec, &data, &Look::new(session.kit(), theme), frame);
    drawing.notes.splice(0..0, problems);
    Ok(drawing)
}

/// What whoever makes a chart should look at. It can be right, so readers of the chart are not told.
pub fn doubts(session: &Session, spec: &Chart) -> Vec<String> {
    let (data, _) = data(session, spec);
    let is_zero = |s: &&SeriesData| {
        s.values.len() > 1 && s.values.iter().all(|v| *v == CellValue::Number(0.0))
    };
    // Most often the formulas look for a word that the data writes in another way.
    let zeros = data.series.iter().filter(is_zero);
    let said = zeros.map(|s| {
        let name = if s.name.is_empty() { "a series" } else { &s.name };
        format!("Every value of {name} is 0. Check that its formulas find their rows.")
    });
    said.collect()
}

/// The cells a text means: whatever [`target::resolve`] finds, or the rows of a table's column,
/// written `Stations[Bikes]`. A whole table counts without its header and totals.
pub fn cells(session: &Session, text: &str) -> Result<Target, Refused> {
    let text = text.trim();
    let (name, column) = match text.strip_suffix(']').and_then(|t| t.split_once('[')) {
        Some((name, column)) => (name, Some(unescaped_column(column))),
        None => (text, None),
    };
    let lower = name.to_lowercase();
    let tables = session.named_tables();
    let Some(table) = tables.iter().find(|t| t.name.to_lowercase() == lower) else {
        return match column {
            Some(_) => Err(target::no_table(session, name)
                .unwrap_or_else(|| Refused(format!("There is no table named `{name}`.")))),
            None => target::resolve(session, text),
        };
    };
    let whole = table.at.range;
    let last = whole.end.row - u32::from(table.totals);
    if last <= whole.start.row {
        return Err(Refused(format!("The table `{}` has no rows.", table.name)));
    }
    let (mut left, mut right) = (whole.start.col, whole.end.col);
    if let Some(column) = column {
        let lower = column.to_lowercase();
        let at = table.columns.iter().position(|c| c.to_lowercase() == lower).ok_or_else(|| {
            Refused(format!(
                "The table `{}` has no column `{column}`. Its columns are {}.",
                table.name,
                table.columns.join(", ")
            ))
        })?;
        left += at as u32;
        right = left;
    }
    let range = CellRange::new(CellPos::new(whole.start.row + 1, left), CellPos::new(last, right));
    Ok(Target { sheet: table.at.sheet.clone(), range })
}

/// A text that names a linked source or a pivot, or one of its columns, as a file keeps it. Its cells
/// become more and fewer with its rows, and nothing would tell a fixed range so.
pub(crate) fn by_name(session: &Session, text: &str) -> Result<Option<String>, Refused> {
    let text = text.trim();
    let (name, column) = match text.strip_suffix(']').and_then(|t| t.split_once('[')) {
        Some((name, column)) => (name, Some(unescaped_column(column).to_lowercase())),
        None => (text, None),
    };
    let same = |block: &&Block| block.name.to_lowercase() == name.to_lowercase();
    let Some(block) = session.blocks().iter().find(same) else { return Ok(None) };
    cells(session, text)?;
    let Some(column) = column else { return Ok(Some(block.name.clone())) };
    let own = block.columns.iter().find(|own| own.to_lowercase() == column);
    Ok(own.map(|own| format!("{}[{}]", block.name, escaped_column(own))))
}

/// The Excel code of a number format by its name.
pub fn code(session: &Session, name: &str) -> Option<String> {
    let own = session.files().parts.get("styles.json").and_then(|s| s.get("formats"));
    let own = own.and_then(|formats| formats.get(name)).and_then(Value::as_str);
    own.map(str::to_string).or_else(|| session.kit().formats.get(name).cloned())
}

/// The Excel code a cell shows with.
pub fn code_at(session: &Session, sheet: &str, pos: CellPos) -> Option<String> {
    let line = session.cells(sheet).get(&pos)?;
    let name = match (&line.format, &line.content) {
        (Some(name), _) => name.as_str(),
        (None, Content::Date(date)) if date.has_time() => "datetime",
        (None, Content::Date(_)) => "date",
        _ => return None,
    };
    code(session, name)
}

/// The cells of a range one by one, across and then down, without the empty end of whole columns.
pub(crate) fn each(session: &Session, at: &Target) -> Result<Vec<CellPos>, Refused> {
    let range = at.range;
    let used = session.used(&at.sheet).map_or(range.start, |used| used.end);
    let bottom = range.end.row.min(used.row.max(range.start.row));
    let right = range.end.col.min(used.col.max(range.start.col));
    let size = u64::from(bottom - range.start.row + 1) * u64::from(right - range.start.col + 1);
    if size > MOST {
        let range = session.address(&at.sheet, range);
        return Err(Refused(format!("{range} is {size} cells, and {MOST} is the most to read.")));
    }
    let rows = range.start.row..=bottom;
    Ok(rows.flat_map(|row| (range.start.col..=right).map(move |c| CellPos::new(row, c))).collect())
}

/// Where a chart reads one of its ranges, and the cells there that it draws.
type Drawn = Result<(Target, Vec<CellPos>), Refused>;

/// The cells that a chart draws.
pub(crate) struct Cells {
    /// The values of each series, and its `x`.
    pub series: Vec<(Drawn, Option<Drawn>)>,
    pub categories: Option<Drawn>,
}

/// The cells that a chart draws: not those in rows that a table's filter leaves out. What belongs to such a
/// cell by its place in another range is left out with it, so that every value keeps its own name.
pub(crate) fn drawn(session: &Session, chart: &Chart) -> Cells {
    let read = |text: &str| -> Drawn {
        let at = cells(session, text)?;
        let all = each(session, &at)?;
        Ok((at, all))
    };
    let mut series: Vec<(Drawn, Option<Drawn>)> =
        chart.series.iter().map(|one| (read(&one.values), one.x.as_deref().map(read))).collect();
    let mut categories = chart.categories.as_deref().map(read);
    if chart.kind == ChartKind::Scatter && categories.is_none() {
        // Each has its own two directions.
        for (values, x) in &mut series {
            leave_out(session, [values].into_iter().chain(x));
        }
    } else {
        let own = series.iter_mut().flat_map(|(values, x)| [values].into_iter().chain(x));
        leave_out(session, own.chain(&mut categories));
    }
    Cells { series, categories }
}

fn leave_out<'a>(session: &Session, all: impl Iterator<Item = &'a mut Drawn>) {
    let mut all: Vec<_> = all.filter_map(|one| one.as_mut().ok()).collect();
    let mut out = BTreeSet::new();
    for (at, cells) in &mut all {
        let rows = LeftOut::of(session, &at.sheet);
        let own = cells.iter().enumerate().filter(|(_, pos)| rows.has(pos.row));
        let own: Vec<usize> = own.map(|(n, _)| n).collect();
        // A range that is out as a whole, such as a series in a row, says nothing about the others.
        match own.len() == cells.len() {
            true => cells.clear(),
            false => out.extend(own),
        }
    }
    if out.is_empty() {
        return;
    }
    for (_, cells) in all {
        let mut n = 0..;
        cells.retain(|_| n.next().is_some_and(|n| !out.contains(&n)));
    }
}

/// The rows of a sheet that the filters of its tables leave out.
pub(crate) struct LeftOut(Vec<(u32, u32)>);

impl LeftOut {
    pub fn of(session: &Session, sheet: &str) -> Self {
        let mut runs = hidden_rows(session.files().parts.get(&format!("sheets/{sheet}.json"))).1;
        runs.sort_unstable();
        Self(runs)
    }

    pub fn has(&self, row: u32) -> bool {
        let after = self.0.partition_point(|(first, _)| *first <= row);
        after > 0 && row <= self.0[after - 1].1
    }
}

/// The values of a range and the format of its first cell that has one.
pub fn values(session: &Session, text: &str) -> Result<(Vec<CellValue>, Option<String>), Refused> {
    let at = cells(session, text)?;
    read(session, &at, each(session, &at)?)
}

fn read(
    session: &Session,
    at: &Target,
    all: Vec<CellPos>,
) -> Result<(Vec<CellValue>, Option<String>), Refused> {
    let format = all.iter().take(100).find_map(|pos| code_at(session, &at.sheet, *pos));
    Ok((all.iter().map(|pos| session.value(&at.sheet, *pos)).collect(), format))
}

/// Which of the cells that a waterfall draws hold a total, by their place among them.
fn totals(session: &Session, series: &Series, at: &Target, all: &[CellPos]) -> Vec<usize> {
    let marked = series.totals.iter().filter_map(|text| cells(session, text).ok());
    let marked: Vec<Target> = marked.filter(|own| own.sheet == at.sheet).collect();
    let is_total = |pos: &CellPos| marked.iter().any(|own| own.range.contains(*pos));
    (0..all.len()).filter(|n| is_total(&all[*n])).collect()
}

/// The totals of a waterfall that nobody has marked yet: the first value, each that is what those before
/// it come to, and each with the look of a total.
pub(crate) fn find_totals(session: &Session, values: &str) -> Result<Vec<String>, Refused> {
    let at = cells(session, values)?;
    let mut all = vec![Ok((at.clone(), each(session, &at)?))];
    leave_out(session, all.iter_mut());
    let all = all.remove(0)?.1;
    let held = session.cells(&at.sheet);
    let is_total = |n: usize| held.get(&all[n]).is_some_and(|line| line.role == Some(Role::Total));
    let read = |pos: &CellPos| match session.value(&at.sheet, *pos) {
        CellValue::Blank => Step::Blank,
        CellValue::Number(n) => Step::Known(n),
        _ => Step::Unknown,
    };
    let values: Vec<Step> = all.iter().map(read).collect();
    let found = waterfall::guess(&values, &is_total);
    let address = |n: usize| session.address(&at.sheet, CellRange::cell(all[n]));
    Ok(found.into_iter().map(address).collect())
}

/// What a chart draws, and what is wrong with the cells it names. A series that cannot be read is
/// empty, so the others are still drawn.
pub fn data(session: &Session, chart: &Chart) -> (ChartData, Vec<String>) {
    let mut problems = Vec::new();
    let found = drawn(session, chart);
    let mut series_of = |drawn: Drawn| {
        let read = drawn.and_then(|(at, all)| read(session, &at, all));
        read.unwrap_or_else(|why| {
            problems.push(why.0);
            Default::default()
        })
    };
    let mut series = Vec::new();
    for (one, (values, x)) in chart.series.iter().zip(found.series) {
        let totals = match &values {
            Ok((at, all)) if chart.kind == ChartKind::Waterfall => totals(session, one, at, all),
            _ => Vec::new(),
        };
        let (values, format) = series_of(values);
        let (x, x_format) = x.map(&mut series_of).unwrap_or_default();
        series.push(SeriesData { name: String::new(), values, x, format, x_format, totals });
    }
    for (data, one) in series.iter_mut().zip(&chart.series) {
        data.name = match &one.name {
            Some(name) => words(session, name).unwrap_or_else(|why| {
                problems.push(why.0);
                String::new()
            }),
            None => String::new(),
        };
    }
    let mut categories = Vec::new();
    if let Some(drawn) = found.categories {
        match drawn {
            Ok((at, all)) => {
                for pos in all {
                    let value = session.value(&at.sheet, pos);
                    let format = code_at(session, &at.sheet, pos);
                    let format =
                        format.and_then(|f| sheet_model::numfmt::NumberFormat::parse(&f).ok());
                    categories.push(Category {
                        text: session.shown(&at.sheet, pos).text,
                        number: if let CellValue::Number(n) = value { Some(n) } else { None },
                        date: format.is_some_and(|f| f.is_date()),
                    });
                }
            }
            Err(why) => problems.push(why.0),
        }
    }
    let axes = chart.axes.iter().flat_map(|a| [&a.category, &a.value, &a.secondary]).flatten();
    let formats: BTreeMap<String, String> = axes
        .filter_map(|axis| axis.format.clone())
        .filter_map(|name| Some((name.clone(), code(session, &name)?)))
        .collect();
    (ChartData { categories, series, formats }, problems)
}

/// Words that a file holds, or the text of the first cell that it points at.
pub fn words(session: &Session, words: &SeriesName) -> Result<String, Refused> {
    match words {
        SeriesName::Text(text) => Ok(text.clone()),
        SeriesName::Cell { range, .. } => {
            let at = target::resolve(session, range)?;
            Ok(session.shown(&at.sheet, at.range.start).text)
        }
    }
}
