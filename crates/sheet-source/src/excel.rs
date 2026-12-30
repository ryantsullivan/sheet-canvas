//! A sheet of an Excel workbook as data: the header is its first row that holds something, and the
//! values are those Excel calculated when it saved the file.

use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use calamine::{CellErrorType, DataRef, Reader, Xlsx};
use sheet_data::infer::{Kept, Typed};
use sheet_data::{Datum, Reads};
use sheet_model::files::{SourceFile, SourceFormat};
use sheet_model::{CellPos, Date, ErrorCode};

use crate::{Found, Row, Unread, Wanted, places};

type Book = Xlsx<BufReader<File>>;

fn bad(path: &str, error: impl std::fmt::Display) -> Unread {
    Unread::new(format!("{path} cannot be read as an Excel workbook: {error}"))
}

/// A formula whose result is not in the file. Programs that write Excel files often leave it out.
const UNSAVED: DataRef = DataRef::Error(CellErrorType::GettingData);

fn is_unsaved(value: &DataRef) -> bool {
    matches!(value, DataRef::Error(CellErrorType::GettingData))
}

pub fn first_sheet(file: &Path, path: &str) -> Result<String, Unread> {
    let source = SourceFile {
        path: path.into(),
        format: SourceFormat::Xlsx,
        sheet: None,
        delimiter: None,
        decimal: None,
        skip: None,
        other: Default::default(),
    };
    open(file, &source).map(|(_, sheet)| sheet)
}

/// Opens the workbook and finds the sheet.
fn open(file: &Path, source: &SourceFile) -> Result<(Book, String), Unread> {
    let raw = File::open(file).map_err(|e| Unread::gone(format!("{} ({e})", source.path)))?;
    let book: Book = Xlsx::new(BufReader::new(raw)).map_err(|e| bad(&source.path, e))?;
    let names = book.sheet_names();
    let name = match &source.sheet {
        None => names.first().cloned(),
        Some(asked) => names.iter().find(|n| n.to_lowercase() == asked.to_lowercase()).cloned(),
    };
    let name = name.ok_or_else(|| {
        let asked = source.sheet.as_deref().unwrap_or_default();
        let all = names.join(", ");
        Unread::new(format!("{} has no sheet `{asked}`; its sheets are {all}", source.path))
    })?;
    Ok((book, name))
}

/// The first and last column, counted from zero, and what the header says.
struct Header {
    first: u32,
    names: Vec<String>,
}

struct Rows {
    count: u64,
    /// The first value to the left or right of the header's columns, and how many there are.
    beside: Option<(CellPos, u64)>,
}

/// Goes through the rows from the header on. A row without a value is left out, as it is no record.
fn rows(
    book: &mut Book,
    sheet: &str,
    source: &SourceFile,
    mut header: impl FnMut(&Header) -> Result<(), Unread>,
    mut row: impl FnMut(u64, &[DataRef]) -> bool,
) -> Result<Rows, Unread> {
    let mut cells = book.worksheet_cells_reader(sheet).map_err(|e| bad(&source.path, e))?;
    let skip = source.skip.unwrap_or(0);
    let mut head: Option<Header> = None;
    let mut line: Vec<(u32, DataRef)> = Vec::new();
    let mut at = 0;
    let mut count = 0;
    let mut beside = None;
    let mut values: Vec<DataRef> = Vec::new();
    loop {
        let cell = cells.next_cell_with_formula_metadata().map_err(|e| bad(&source.path, e))?;
        let place = cell.as_ref().map(|cell| cell.pos);
        if place.is_none_or(|(r, _)| r != at) && !line.is_empty() {
            match &head {
                None => {
                    let (first, last) = (line[0].0, line[line.len() - 1].0);
                    let mut names = vec![String::new(); (last - first + 1) as usize];
                    for (col, value) in &line {
                        names[(col - first) as usize] = shown(value).trim().to_string();
                    }
                    let found = Header { first, names };
                    header(&found)?;
                    head = Some(found);
                }
                Some(head) => {
                    values.clear();
                    values.resize(head.names.len(), DataRef::Empty);
                    let mut any = false;
                    for (col, value) in line.drain(..) {
                        // Notes beside the table are not part of it.
                        let place = col.checked_sub(head.first).map(|c| c as usize);
                        if let Some(slot) = place.and_then(|place| values.get_mut(place)) {
                            *slot = value;
                            any = true;
                        } else {
                            beside.get_or_insert((CellPos::new(at + 1, col + 1), 0)).1 += 1;
                        }
                    }
                    if any {
                        count += 1;
                        if !row(count, &values) {
                            return Ok(Rows { count, beside });
                        }
                    }
                }
            }
            line.clear();
        }
        let (Some(cell), Some((r, c))) = (cell, place) else { break };
        at = r;
        let value = match (cell.value, cell.formula) {
            (DataRef::Empty, Some(_)) => UNSAVED,
            (value, _) => value,
        };
        let blank = match &value {
            DataRef::Empty => true,
            DataRef::String(text) => text.trim().is_empty(),
            DataRef::SharedString(text) => text.trim().is_empty(),
            _ => false,
        };
        if !blank && r >= skip {
            line.push((c, value));
        }
    }
    if head.is_none() {
        return Err(Unread::new(format!("the sheet `{sheet}` of {} is empty", source.path)));
    }
    Ok(Rows { count, beside })
}

fn kept<'a>(value: &'a DataRef) -> Kept<'a> {
    match value {
        DataRef::Empty => Kept::Blank,
        DataRef::Int(n) => Kept::Number(*n as f64),
        DataRef::Float(n) => Kept::Number(*n),
        DataRef::String(text) => Kept::Text(text),
        DataRef::SharedString(text) => Kept::Text(text),
        DataRef::Bool(b) => Kept::Bool(*b),
        // A time of day on its own is a part of a day, also where day 0 is a date.
        DataRef::DateTime(at) if at.as_f64() < 1.0 => Kept::Number(at.as_f64()),
        DataRef::DateTime(at) if at.is_datetime() => {
            // By its calendar date, since a file may count its days from 1904.
            let (year, month, day, h, m, s, _) = at.to_ymd_hms_milli();
            let date = Date::from_ymd(year.into(), month.into(), day.into());
            let seconds = u32::from(h) * 3600 + u32::from(m) * 60 + u32::from(s);
            let date = date.and_then(|d| if seconds == 0 { Some(d) } else { d.at(seconds) });
            match date {
                Some(date) => Kept::Date(date.serial()),
                None => Kept::Error(ErrorCode::Num),
            }
        }
        DataRef::DateTime(at) => Kept::Number(at.as_f64()),
        DataRef::DateTimeIso(text) | DataRef::DurationIso(text) => Kept::Text(text),
        DataRef::Error(error) => Kept::Error(match error {
            CellErrorType::Div0 => ErrorCode::Div0,
            CellErrorType::NA => ErrorCode::NotAvailable,
            CellErrorType::Name => ErrorCode::Name,
            CellErrorType::Null => ErrorCode::Null,
            CellErrorType::Num => ErrorCode::Num,
            CellErrorType::Ref => ErrorCode::Ref,
            CellErrorType::Value => ErrorCode::Value,
            CellErrorType::GettingData => ErrorCode::GettingData,
            _ => ErrorCode::Unknown,
        }),
    }
}

fn shown(value: &DataRef) -> String {
    match kept(value) {
        Kept::Blank | Kept::Error(_) => String::new(),
        Kept::Number(n) => n.to_string(),
        Kept::Date(n) => Date::from_serial(n).map(|d| d.to_string()).unwrap_or_default(),
        Kept::Bool(b) => if b { "TRUE" } else { "FALSE" }.into(),
        Kept::Text(text) => text.to_string(),
    }
}

pub fn discover(file: &Path, source: &SourceFile, empty: &[String]) -> Result<Found, Unread> {
    let (mut book, sheet) = open(file, source)?;
    let mut names = Vec::new();
    let mut unsaved = 0;
    let columns = std::cell::RefCell::new(Vec::new());
    let Rows { count, beside } = rows(
        &mut book,
        &sheet,
        source,
        |header| {
            names.clone_from(&header.names);
            *columns.borrow_mut() = vec![Typed::default(); names.len()];
            Ok(())
        },
        |_, row| {
            unsaved += row.iter().filter(|value| is_unsaved(value)).count();
            for (column, value) in columns.borrow_mut().iter_mut().zip(row) {
                column.see(kept(value), empty);
            }
            true
        },
    )?;
    let columns =
        names.into_iter().zip(columns.into_inner().into_iter().map(Typed::finish)).collect();
    let mut source = source.clone();
    let several = book.sheet_names().len() > 1;
    if several && source.sheet.is_none() {
        source.sheet = Some(sheet);
    }
    let mut notes = Vec::new();
    if let Some((first, more)) = beside {
        notes.push(format!(
            "Left out, because no header is above them: {more} values, the first in {first}. If the \
             header is further down, set `skip` to the number of rows above it."
        ));
    }
    if unsaved > 0 {
        notes.push(format!(
            "{unsaved} formulas have no result in the file, so they are errors here. Open and save it in \
             Excel to put that right."
        ));
    }
    Ok(Found { source, columns, rows: count, notes })
}

pub fn scan(file: &Path, from: &Reads, columns: &mut [Wanted], row: Row) -> Result<(), Unread> {
    let (mut book, sheet) = open(file, &from.source)?;
    let found = std::cell::RefCell::new(Vec::new());
    let wanted = std::cell::RefCell::new(columns);
    let mut spare: Vec<String> = Vec::new();
    rows(
        &mut book,
        &sheet,
        &from.source,
        |header| {
            *found.borrow_mut() =
                places(&from.source.path, header.names.clone(), &wanted.borrow())?;
            Ok(())
        },
        |at, values| {
            let (found, mut wanted) = (found.borrow(), wanted.borrow_mut());
            spare.resize(found.len(), String::new());
            let each = wanted.iter_mut().zip(found.iter()).zip(&mut spare);
            let out: Vec<Datum> = each
                .map(|((c, place), spare)| {
                    let value = &values[*place];
                    if is_unsaved(value) {
                        c.remark(|| {
                            format!(
                                "the formula in row {at} has no result in the file; open and save it in Excel"
                            )
                        });
                    }
                    c.typed(at, kept(value), &from.empty, spare)
                })
                .collect();
            row(&out)
        },
    )?;
    Ok(())
}
