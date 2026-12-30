//! Sizes, outlines, merges and frozen panes: where a sheet's cells sit, before they are written.

use rust_xlsxwriter as xl;
use sheet_model::{CellPos, CellRange, MAX_COLS, MAX_ROWS};

use crate::book::{Band, Book, Sheet};
use crate::xlsx::{ExportError, at0, look};

/// Excel's own size for a row, in pixels.
const ROW: f64 = 20.0;

/// How wide Excel makes a column by itself, in pixels, by the width of a digit in the font.
const COLUMNS: [(f64, u32); 7] =
    [(6.0, 56), (7.0, 64), (8.0, 72), (9.0, 80), (11.0, 96), (12.0, 104), (13.0, 120)];

/// How many rows below the last cell keep a size or stay hidden.
const BELOW: u32 = 10_000;

/// The most cells one merge covers. The file holds each of them.
const MOST_MERGED: u64 = 100_000;

/// Sets the font that Excel measures columns in.
pub fn defaults(file: &mut xl::Workbook, book: &Book) -> Result<(), ExportError> {
    let Some((font, size)) = &book.font else { return Ok(()) };
    // How wide a digit is for the height of the font. Most plain fonts are like Arial.
    let of_height = match &font[..] {
        "Arial Narrow" => 0.456,
        "Calibri" | "Aptos Narrow" | "Times New Roman" | "Garamond" => 0.507,
        "Verdana" => 0.636,
        _ => 0.556,
    };
    let digit = (size * 96.0 / 72.0 * of_height).floor();
    let nearest = COLUMNS.iter().min_by(|a, b| (a.0 - digit).abs().total_cmp(&(b.0 - digit).abs()));
    let column = nearest.map_or(64, |(_, column)| *column);
    let format = xl::Format::new().set_font_name(font).set_font_size(*size);
    file.set_default_format(&format, ROW as u32, column)?;
    Ok(())
}

pub fn lay_out(out: &mut xl::Worksheet, sheet: &Sheet, book: &Book) -> Result<(), ExportError> {
    if let Some(height) = book.row_height {
        out.set_default_row_height(points(height));
    }
    if let Some(width) = book.column_width {
        out.set_column_range_width_pixels(0, (MAX_COLS - 1) as u16, pixels(width))?;
    }
    for band in &sheet.columns {
        let (first, last) = ((band.first - 1) as u16, (band.last - 1) as u16);
        if let Some(size) = band.size {
            out.set_column_range_width_pixels(first, last, pixels(size))?;
        }
        if band.hidden {
            out.set_column_range_hidden(first, last)?;
        }
    }
    // The writer below us leaves out a height that is Excel's own, and the row would then grow with
    // its text. One pixel more keeps it.
    let is_own = |size: f64| book.row_height.unwrap_or(ROW) == ROW && size.round() == ROW;
    let height = |size: f64| points(if is_own(size) { ROW + 1.0 } else { size });
    // Every row takes space in the file, so what goes on below the cells ends soon after them.
    let used = sheet.cells.keys().map(|at| at.row).max().unwrap_or(0);
    let end = |first: u32, last: u32| last.min(used.max(first) + BELOW);
    for band in &sheet.rows {
        let last = end(band.first, band.last);
        for row in band.first - 1..last {
            if let Some(size) = band.size {
                out.set_row_height(row, height(size))?;
            }
            if band.hidden {
                out.set_row_hidden(row)?;
            }
        }
        // Excel hides all rows it is not told about, so the ones above are given their height.
        if band.hidden && band.last == MAX_ROWS && band.first <= used + BELOW {
            out.hide_unused_rows(true);
            let sized = |row| sheet.rows.iter().any(|b| b.size.is_some() && holds(b, row));
            for row in (1..band.first).filter(|row| !sized(*row)) {
                out.set_row_height(row - 1, height(book.row_height.unwrap_or(ROW)))?;
            }
        }
    }
    for (first, last, collapsed) in groups(&sheet.columns) {
        let group = if collapsed {
            xl::Worksheet::group_columns_collapsed
        } else {
            xl::Worksheet::group_columns
        };
        group(out, (first - 1) as u16, (last - 1) as u16)?;
    }
    for (first, last, collapsed) in groups(&sheet.rows) {
        let group =
            if collapsed { xl::Worksheet::group_rows_collapsed } else { xl::Worksheet::group_rows };
        group(out, first - 1, end(first, last) - 1)?;
    }
    merge(out, sheet, book)?;
    if let Some(at) = sheet.freeze {
        let (row, col) = at0(at);
        out.set_freeze_panes(row, col)?;
        // What stays in place on the screen comes back on every printed page.
        if row > 0 && sheet.print.rows.is_none() {
            out.set_repeat_rows(0, row - 1)?;
        }
    }
    if let Some((first, last)) = sheet.print.rows {
        out.set_repeat_rows(first - 1, last - 1)?;
    }
    if let Some((first, last)) = sheet.print.cols {
        out.set_repeat_columns((first - 1) as u16, (last - 1) as u16)?;
    }
    // The writer knows one area, so of several it gets the cells around them all.
    if let Some(area) = sheet.print.areas.iter().copied().reduce(around) {
        let ((row, col), (to_row, to_col)) = (at0(area.start), at0(area.end));
        out.set_print_area(row, col, to_row, to_col)?;
    }
    Ok(())
}

/// The cells of two ranges and what lies between them.
fn around(a: CellRange, b: CellRange) -> CellRange {
    let start = CellPos::new(a.start.row.min(b.start.row), a.start.col.min(b.start.col));
    CellRange::new(start, CellPos::new(a.end.row.max(b.end.row), a.end.col.max(b.end.col)))
}

fn pixels(size: f64) -> u32 {
    size.round().max(0.0) as u32
}

/// Excel keeps row heights in points, up to 409.
fn points(size: f64) -> f64 {
    (size.max(0.0) * 0.75).min(409.0)
}

fn holds(band: &Band, row: u32) -> bool {
    (band.first..=band.last).contains(&row)
}

/// Every outline group, outer ones first, with whether it is closed. Excel nests groups one level at
/// a time, so rows at level 2 are in a group of each level.
pub fn groups(bands: &[Band]) -> Vec<(u32, u32, bool)> {
    let mut found: Vec<(u32, u32, bool)> = Vec::new();
    for level in 1..=7 {
        let mut inside: Vec<_> = bands.iter().filter(|band| band.level >= level).collect();
        inside.sort_by_key(|band| band.first);
        let start = found.len();
        for band in inside {
            let closed = band.collapsed && band.level == level;
            match found[start..].last_mut() {
                Some((_, last, collapsed)) if band.first <= *last + 1 => {
                    *last = band.last.max(*last);
                    *collapsed |= closed;
                }
                _ => found.push((band.first, band.last, closed)),
            }
        }
    }
    found
}

/// Why Excel cannot hold a merge on `sheet` beside the ones in `merges`, if it cannot.
pub fn check_merge(range: &CellRange, merges: &[CellRange], sheet: &Sheet) -> Option<&'static str> {
    let mut arrays = sheet.cells.values().filter_map(|cell| cell.array);
    if range.start == range.end {
        Some("it is one cell")
    } else if merges.iter().any(|other| other.overlaps(range)) {
        Some("another merge covers some of its cells")
    } else if sheet.tables.iter().any(|table| table.range.overlaps(range)) {
        Some("a table covers some of its cells")
    } else if arrays.any(|array| array.range.overlaps(range)) {
        Some("an array formula fills some of its cells")
    } else if u64::from(range.rows()) * u64::from(range.cols()) > MOST_MERGED {
        Some("it covers more than 100,000 cells")
    } else {
        None
    }
}

fn merge(out: &mut xl::Worksheet, sheet: &Sheet, book: &Book) -> Result<(), ExportError> {
    for (i, range) in sheet.merges.iter().enumerate() {
        if let Some(why) = check_merge(range, &sheet.merges[..i], sheet) {
            let (sheet, range) = (sheet.name.clone(), range.to_string());
            return Err(ExportError::Merge { sheet, range, why });
        }
        let ((row, col), (last_row, last_col)) = (at0(range.start), at0(range.end));
        out.merge_range(row, col, last_row, last_col, "", &look(sheet, book, range.start))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_nest_one_level_at_a_time() {
        let band = |first, last, level, collapsed| Band {
            first,
            last,
            level,
            collapsed,
            ..Band::default()
        };
        let bands = [band(2, 3, 1, false), band(4, 6, 2, true), band(7, 7, 1, false)];
        assert_eq!(groups(&bands), [(2, 7, false), (4, 6, true)]);
        // A group with nothing at its own level still counts as one.
        assert_eq!(groups(&[band(4, 6, 2, false)]), [(4, 6, false), (4, 6, false)]);
        assert_eq!(groups(&[band(1, 2, 1, false), band(4, 5, 1, true)]).len(), 2);
    }
}
