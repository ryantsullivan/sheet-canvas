//! A range as other canvases read it from a file: the `sheet-range.v1` format, with values in place of
//! formulas.

use sheet_model::address::{MAX_COLS, MAX_ROWS, col_name};
use sheet_model::files::{ColumnKind, PublishedColumn, PublishedRange, PublishedValue};
use sheet_model::files::{RangeSource, RangeV1};
use sheet_model::numfmt::NumberFormat;
use sheet_model::{CellPos, CellRange, CellValue, Date, ErrorCode};

use crate::blocks::Block;
use crate::session::{Refused, Session};
use crate::target::Target;
use crate::{chart, draw};

/// The most cells of one file. It is read whole, and git keeps every version.
const MOST: usize = 100_000;
/// The code of a cell without a format, for one in a column that has a format.
const GENERAL: &str = "General";

/// What to publish, and what a file says that its cells do not.
pub struct Ask {
    pub name: String,
    pub title: Option<String>,
    /// The workbook's path in the project.
    pub workbook: String,
    /// Whether the first row names the columns. None goes by what the sheet says of it.
    pub header: Option<bool>,
}

/// A range ready for its file, but for the hash and the commit of its source.
pub struct Published {
    pub range: PublishedRange,
    pub header: bool,
    /// The cells with an error, which readers get as an error.
    pub errors: Vec<CellPos>,
    pub hidden_rows: usize,
    pub hidden_columns: usize,
    /// The linked data or pivots of which the cells hold only the first rows.
    pub cut: Vec<String>,
}

pub fn publish(session: &Session, at: &Target, ask: Ask) -> Result<Published, Refused> {
    if let Some(why) = session.calc_problem() {
        return Err(Refused(format!("Nothing can be published before it is calculated. {why}")));
    }
    let at = &within(session, at);
    let (cols, rows) = draw::seen(session, at);
    if session.is_unknown(at) {
        let blocks = session.blocks().iter().filter(|block| block.at.sheet == at.sheet);
        let mut gaps = blocks.filter(|b| b.unknown.iter().any(|gap| gap.overlaps(&at.range)));
        let why = match gaps.next() {
            Some(Block { name, problem: Some((_, why)), .. }) => format!("{name}: {why}"),
            Some(block) => format!("{} shows only its first rows there", block.name),
            None => "a filled formula did not reach all its cells".into(),
        };
        return Err(Refused(format!(
            "{} is missing values, which readers would take for empty cells. {}.",
            session.address(&at.sheet, at.range),
            why.trim_end_matches('.')
        )));
    }
    if cols.is_empty() || rows.is_empty() {
        let address = session.address(&at.sheet, at.range);
        return Err(Refused(format!("{address} is hidden. Publish cells that show.")));
    }
    if cols.len() * rows.len() > MOST {
        return Err(Refused(format!(
            "{} is {} cells, and a published range has at most {MOST}. Publish a summary, such as a \
             pivot.",
            session.address(&at.sheet, at.range),
            cols.len() * rows.len()
        )));
    }
    // The header is the first row of the range, also when it is hidden.
    let first = at.range.start.row;
    let header = ask.header.unwrap_or_else(|| draw::has_header(session, at, &cols, first));
    let body: Vec<u32> = rows.iter().copied().filter(|row| !header || *row != first).collect();
    if body.is_empty() {
        return Err(Refused("There are no rows under the header to publish.".into()));
    }

    // A file that was made without results has cells that wait for good. Those are errors.
    let loading = session.blocks().iter().any(Block::waits);
    let mut errors = Vec::new();
    let mut check = |pos: CellPos| {
        let value = session.value(&at.sheet, pos);
        if loading && value == CellValue::error(ErrorCode::GettingData) {
            return Err(Refused(format!(
                "{} still waits for its data. Publish again in a moment.",
                session.address(&at.sheet, CellRange::cell(pos))
            )));
        }
        if matches!(value, CellValue::Error { .. }) {
            errors.push(pos);
        }
        Ok(value)
    };
    let mut columns = Vec::new();
    let mut down = Vec::new();
    for &col in &cols {
        let mut kinds = Vec::new();
        let mut cells = Vec::new();
        for &row in &body {
            let pos = CellPos::new(row, col);
            let value = check(pos)?;
            let format = chart::code_at(session, &at.sheet, pos);
            let (value, kind) = read(value, format.as_deref());
            if let Some(kind) = kind.filter(|kind| !kinds.contains(kind)) {
                kinds.push(kind);
            }
            let is_number = matches!(kind, Some(ColumnKind::Number | ColumnKind::Date));
            cells.push((value, is_number.then(|| format.unwrap_or_else(|| GENERAL.into()))));
        }
        let own = cells.iter().find_map(|(_, format)| format.clone());
        let name = match header {
            true => {
                let pos = CellPos::new(first, col);
                check(pos)?;
                session.shown(&at.sheet, pos).text.trim().to_string()
            }
            false => String::new(),
        };
        columns.push(PublishedColumn {
            name: if name.is_empty() { col_name(col) } else { name },
            kind: match kinds[..] {
                [only] => only,
                _ => ColumnKind::Mixed,
            },
            format: own.clone().filter(|code| code != GENERAL),
            other: Default::default(),
        });
        for (_, format) in &mut cells {
            if *format == own {
                *format = None;
            }
        }
        down.push(cells);
    }
    errors.sort();

    let formatted = down.iter().flatten().any(|(_, format)| format.is_some());
    let mut down: Vec<_> = down.into_iter().map(Vec::into_iter).collect();
    let (values, formats): (Vec<Vec<_>>, Vec<Vec<_>>) =
        body.iter().map(|_| down.iter_mut().filter_map(Iterator::next).unzip()).unzip();
    let cut = session.blocks().iter().filter(|block| {
        block.cut_from.is_some() && block.at.sheet == at.sheet && block.at.range.overlaps(&at.range)
    });
    let size = |from: u32, to: u32| (to - from + 1) as usize;
    let whole = at.range;
    Ok(Published {
        header,
        errors,
        hidden_rows: size(whole.start.row, whole.end.row) - body.len() - usize::from(header),
        hidden_columns: size(whole.start.col, whole.end.col) - cols.len(),
        cut: cut.map(|block| block.name.clone()).collect(),
        range: PublishedRange {
            format: RangeV1::SheetRange,
            name: ask.name,
            title: ask.title,
            source: RangeSource {
                workbook: ask.workbook,
                range: session.address(&at.sheet, at.range),
                hash: String::new(),
                commit: None,
                other: Default::default(),
            },
            columns,
            rows: values,
            formats: formatted.then_some(formats),
            other: Default::default(),
        },
    })
}

/// Whole columns and rows, as far as the sheet has anything.
fn within(session: &Session, at: &Target) -> Target {
    let (from, mut to) = (at.range.start, at.range.end);
    let used = session.used(&at.sheet).map_or(from, |used| used.end);
    if from.row == 1 && to.row == MAX_ROWS {
        to.row = used.row.max(from.row);
    }
    if from.col == 1 && to.col == MAX_COLS {
        to.col = used.col.max(from.col);
    }
    Target { sheet: at.sheet.clone(), range: CellRange::new(from, to) }
}

/// A value as the file holds it, and the kind it gives its column.
fn read(value: CellValue, format: Option<&str>) -> (PublishedValue, Option<ColumnKind>) {
    match value {
        CellValue::Blank => (PublishedValue::Blank, None),
        CellValue::Number(n) => {
            // A time or a duration is a number, as a date holds a day.
            let format = format.and_then(|code| NumberFormat::parse(code).ok());
            let is_day = format.is_some_and(|format| format.is_day());
            match is_day.then(|| Date::from_serial(n)).flatten() {
                Some(date) => (
                    PublishedValue::Date { date, other: Default::default() },
                    Some(ColumnKind::Date),
                ),
                None => (PublishedValue::Number(n), Some(ColumnKind::Number)),
            }
        }
        CellValue::Bool(b) => (PublishedValue::Bool(b), Some(ColumnKind::Boolean)),
        CellValue::Text(text) => (PublishedValue::Text(text), Some(ColumnKind::Text)),
        CellValue::Error { error } => {
            (PublishedValue::Error { error, other: Default::default() }, None)
        }
    }
}

/// The same as CSV: full numbers, dates as `2027-01-31` and errors by their code.
pub fn csv(range: &PublishedRange) -> String {
    let quoted = |text: &str| match text.contains([',', '"', '\n', '\r']) {
        true => format!("\"{}\"", text.replace('"', "\"\"")),
        false => text.to_string(),
    };
    let text = |value: &PublishedValue| match value {
        PublishedValue::Blank => String::new(),
        PublishedValue::Number(n) => n.to_string(),
        PublishedValue::Bool(b) => if *b { "TRUE" } else { "FALSE" }.to_string(),
        PublishedValue::Text(text) => quoted(text),
        PublishedValue::Date { date, .. } => String::from(*date),
        PublishedValue::Error { error, .. } => error.to_string(),
    };
    let head = range.columns.iter().map(|column| quoted(&column.name)).collect::<Vec<_>>();
    let rows = range.rows.iter().map(|row| row.iter().map(text).collect());
    std::iter::once(head).chain(rows).map(|row: Vec<String>| row.join(",") + "\n").collect()
}
