//! The Excel writer. rust_xlsxwriter writes the parts; this module maps a [`Book`] onto it and
//! refuses what Excel would have to repair, and [`crate::patch`] finishes the calculated values it
//! cannot carry.

use std::collections::HashSet;

use rust_xlsxwriter as xl;
use sheet_model::{CellPos, CellRange, CellValue, ErrorCode};

use crate::arrays::{self, Ranges};
use crate::book::{Align, ArrayFormula, Book, Cell, Line, Name, Sheet, Style, Table, Vertical};
use crate::formula::{Unwritable, is_complete, stored};
use crate::{chart, layout, patch, rules, sparks, threads};

#[derive(Debug, thiserror::Error)]
pub enum ExportError {
    #[error("The workbook has no sheets, and Excel needs at least one.")]
    NoSheets,
    #[error("{sheet}!{at}: the formula is longer than the 8,192 characters Excel allows.")]
    FormulaTooLong { sheet: String, at: String },
    #[error(
        "The formula in {sheet}!{at} holds a text longer than the 255 characters Excel allows. \
         Put the text in a cell of its own, or join shorter ones with `&`."
    )]
    LongText { sheet: String, at: String },
    #[error("{sheet}!{at}: the formula names a table column without its table, and is not in one.")]
    NoTable { sheet: String, at: String },
    #[error("{sheet}!{at}: the formula cannot be read, and Excel would not open the file with it.")]
    Unreadable { sheet: String, at: String },
    #[error("{sheet}!{at}: `@` needs a range after it.")]
    LoneAt { sheet: String, at: String },
    #[error("{sheet}!{at}: `#` needs a cell with a spilled range before it.")]
    LoneSpill { sheet: String, at: String },
    #[error("{sheet}!{at}: a LAMBDA with an optional parameter cannot be written to Excel yet.")]
    Optional { sheet: String, at: String },
    #[error("{sheet}!{at}: the result is longer than the 32,767 characters Excel can show.")]
    TextTooLong { sheet: String, at: String },
    #[error("{sheet}!{at}: an array formula's range must start at its own cell.")]
    ArrayElsewhere { sheet: String, at: String },
    #[error("The name {name} stands for a formula that cannot be written to Excel.")]
    Name { name: String },
    #[error("Table {table} needs at least one row between its header and its totals.")]
    TableRows { table: String },
    #[error("Table {table} needs one column for each column of its range.")]
    TableColumns { table: String },
    #[error("Table {table}: the header cell {at} must hold the column name `{header}`.")]
    TableHeader { table: String, at: String, header: String },
    #[error("The table name {table} is used more than once.")]
    TableName { table: String },
    #[error("{sheet}!{range} cannot be merged: {why}.")]
    Merge { sheet: String, range: String, why: &'static str },
    #[error("The PivotTable {pivot} cannot be written to Excel: {why}.")]
    Pivot { pivot: String, why: &'static str },
    #[error("The rule on {sheet}!{range} cannot be written to Excel: {why}.")]
    Rule { sheet: String, range: String, why: &'static str },
    #[error("Chart {chart} reads the sheet `{sheet}`, which is not in the workbook.")]
    ChartSheet { chart: String, sheet: String },
    #[error("Chart {chart} has a series that reads more than one row or column.")]
    ChartRange { chart: String },
    #[error("Chart {chart} cannot be combined: only column, line and area charts share a plot.")]
    ChartMix { chart: String },
    #[error("Excel cannot hold this workbook: {0}")]
    Excel(#[from] xl::XlsxError),
    #[error("The Excel package could not be finished: {0}")]
    Package(#[from] zip::result::ZipError),
    #[error("The Excel package could not be read back: {0}")]
    Io(#[from] std::io::Error),
}

/// Writes `book` as an Excel workbook.
pub fn write_xlsx(book: &Book) -> Result<Vec<u8>, ExportError> {
    if book.sheets.is_empty() {
        return Err(ExportError::NoSheets);
    }
    chart::check(book)?;
    let mut file = xl::Workbook::new();
    let mut properties = xl::DocProperties::new();
    if let Some(title) = &book.title {
        properties = properties.set_title(title);
    }
    if let Some(mark) = &book.mark {
        properties = properties.set_custom_property("SheetCanvasExport", mark.as_str());
    }
    file.set_properties(&properties);
    layout::defaults(&mut file, book)?;
    let ranges = arrays::ranges(book);
    let first_shown = book.sheets.iter().position(|sheet| !sheet.hidden).unwrap_or(0);
    let mut table_names = HashSet::new();
    for (i, sheet) in book.sheets.iter().enumerate() {
        for table in &sheet.tables {
            if !table_names.insert(table.name.to_lowercase()) {
                return Err(ExportError::TableName { table: table.name.clone() });
            }
        }
        let out = file.add_worksheet();
        layout::lay_out(out, sheet, book)?;
        write_sheet(out, sheet, book, &ranges)?;
        // Excel needs one sheet to open on.
        if i == first_shown {
            out.set_active(true).set_first_tab(true);
        } else {
            out.set_hidden(sheet.hidden);
        }
    }
    let mut formulas = Vec::new();
    for name in &book.names {
        let text = stored_name(name);
        formulas.push(text.ok_or_else(|| ExportError::Name { name: name.name.clone() })?);
    }
    for (name, formula) in book.names.iter().zip(patch::prefixed(&formulas)?) {
        let full = match &name.sheet {
            Some(sheet) => format!("{}!{}", quoted(sheet), name.name),
            None => name.name.clone(),
        };
        file.define_name(full, &formula)?;
    }
    patch::finish(&file.save_to_buffer()?, book, &ranges)
}

fn quoted(sheet: &str) -> String {
    format!("'{}'", sheet.replace('\'', "''"))
}

fn write_sheet(
    out: &mut xl::Worksheet,
    sheet: &Sheet,
    book: &Book,
    ranges: &Ranges,
) -> Result<(), ExportError> {
    out.set_name(&sheet.name)?;
    out.set_screen_gridlines(!sheet.hide_gridlines);
    // Printed, a sheet is one page wide and as many pages long as it needs.
    out.set_landscape().set_print_fit_to_pages(1, 0);
    // Tables first: adding one writes its header, formulas and totals, and the cells that follow
    // put the same content in their place, with its calculated values and styles.
    for table in &sheet.tables {
        write_table(out, sheet, table)?;
    }
    // Array formulas next: each fills its range with zeros, which the calculated cells replace.
    let (arrays, plain): (Vec<_>, Vec<_>) =
        sheet.cells.iter().partition(|(_, cell)| cell.array.is_some());
    for (&at, cell) in arrays.into_iter().chain(plain) {
        let format = look(sheet, book, at);
        write_cell(out, book, sheet, at, cell, &format, ranges)?;
    }
    rules::write(out, sheet, book)?;
    sparks::write(out, sheet)?;
    for (i, chart) in sheet.charts.iter().enumerate() {
        let (row, col) = at0(chart.at);
        // The writer below us keeps one chart for each place, so another one there stands a little
        // to its side.
        let aside = sheet.charts[..i].iter().filter(|other| other.at == chart.at).count() as u32;
        let drawn = chart::draw(chart, &book.chart_look);
        out.insert_chart_with_offset(row, col, &drawn, aside, aside)?;
    }
    Ok(())
}

/// Row and column counted from zero, as the writer below us counts them.
pub fn at0(at: CellPos) -> (u32, u16) {
    (at.row - 1, (at.col - 1) as u16)
}

fn write_cell(
    out: &mut xl::Worksheet,
    book: &Book,
    sheet: &Sheet,
    at: CellPos,
    cell: &Cell,
    format: &xl::Format,
    ranges: &Ranges,
) -> Result<(), ExportError> {
    let (row, col) = at0(at);
    if !cell.comments.is_empty() {
        let (author, words) = threads::note(&sheet.name, at, &cell.comments);
        let note = xl::Note::new(words).set_author(author).add_author_prefix(false);
        out.insert_note(row, col, &note)?;
    }
    if let Some(link) = &cell.link {
        // It comes with a text, which what the cell holds then replaces.
        out.write_url_with_format(row, col, to_follow(link, &sheet.name).as_str(), format)?;
    }
    if let Some(formula) = &cell.formula {
        return write_formula(out, sheet, at, cell, formula, format, ranges);
    }
    if sheet.is_fixed_total(at) {
        let total = excel(&fixed(&cell.value)).set_result(cached(&cell.value));
        out.write_formula_with_format(row, col, total, format)?;
        return Ok(());
    }
    match &cell.value {
        CellValue::Blank => out.write_blank(row, col, format)?,
        CellValue::Number(n) if n.is_finite() => {
            out.write_number_with_format(row, col, *n, format)?
        }
        CellValue::Text(text) if text.is_empty() => out.write_blank(row, col, format)?,
        CellValue::Text(_) if !cell.words.is_empty() => {
            let looks: Vec<xl::Format> =
                cell.words.iter().map(|(_, look)| in_font(look.clone(), book)).collect();
            let texts = cell.words.iter().map(|(text, _)| text.as_str());
            let parts: Vec<(&xl::Format, &str)> = looks.iter().zip(texts).collect();
            out.write_rich_string_with_format(row, col, &parts, format)?
        }
        CellValue::Text(text) => out.write_string_with_format(row, col, text, format)?,
        CellValue::Bool(b) => out.write_boolean_with_format(row, col, *b, format)?,
        // The writer has no plain error cell, so this is a formula until the finishing step.
        value => {
            let error = cached(value);
            let result = format!("{}{error}", patch::ERROR_MARK);
            let formula = xl::Formula::new(&error).set_result(result);
            out.write_formula_with_format(row, col, formula, format)?
        }
    };
    Ok(())
}

/// An address as the writer below us takes it. A place in the workbook always names its sheet.
fn to_follow(link: &str, sheet: &str) -> String {
    let Some(place) = link.strip_prefix('#') else { return link.to_string() };
    let place = place.replace("%20", " ");
    match place.parse::<CellRange>() {
        Ok(_) => format!("internal:{}!{place}", quoted(sheet)),
        Err(_) => format!("internal:{place}"),
    }
}

fn write_formula(
    out: &mut xl::Worksheet,
    sheet: &Sheet,
    at: CellPos,
    cell: &Cell,
    formula: &str,
    format: &xl::Format,
    ranges: &Ranges,
) -> Result<(), ExportError> {
    let text = stored_formula(formula, &cell.value, &sheet.name, at, &sheet.tables)?;
    let here = ArrayFormula { range: CellRange::cell(at), dynamic: true };
    // An engine may call every formula that uses a name an array of one cell, so for one cell the
    // text decides, and formulas on single cells stay plain ones that every reader knows.
    let given = cell.array.filter(|array| *array != here);
    let array = given.or(arrays::needs_mark(&text, ranges).then_some(here));
    let text = excel(&text).set_result(cached(&cell.value));
    let (row, col) = at0(at);
    match array {
        None => out.write_formula_with_format(row, col, text, format)?,
        Some(array) => {
            if array.range.start != at {
                let (sheet, at) = (sheet.name.clone(), at.to_string());
                return Err(ExportError::ArrayElsewhere { sheet, at });
            }
            let (last_row, last_col) = at0(array.range.end);
            let write = if array.dynamic {
                xl::Worksheet::write_dynamic_array_formula_with_format
            } else {
                xl::Worksheet::write_array_formula_with_format
            };
            write(out, row, col, last_row, last_col, text, format)?
        }
    };
    Ok(())
}

fn stored_formula(
    formula: &str,
    value: &CellValue,
    sheet: &str,
    at: CellPos,
    tables: &[Table],
) -> Result<String, ExportError> {
    let (sheet, cell) = (sheet.to_string(), at.to_string());
    if *value == CellValue::error(ErrorCode::Unreadable) {
        return Err(ExportError::Unreadable { sheet, at: cell });
    }
    if matches!(value, CellValue::Text(t) if t.encode_utf16().count() > 32_767) {
        return Err(ExportError::TextTooLong { sheet, at: cell });
    }
    stored(formula, at, tables).map_err(|e| {
        let at = cell;
        match e {
            Unwritable::TooLong => ExportError::FormulaTooLong { sheet, at },
            Unwritable::LongText => ExportError::LongText { sheet, at },
            Unwritable::NoTable => ExportError::NoTable { sheet, at },
            Unwritable::LoneAt => ExportError::LoneAt { sheet, at },
            Unwritable::LoneSpill => ExportError::LoneSpill { sheet, at },
            Unwritable::Optional => ExportError::Optional { sheet, at },
        }
    })
}

/// Why a cell's formula cannot be written, if it cannot.
pub fn check_formula(
    formula: &str,
    value: &CellValue,
    sheet: &str,
    at: CellPos,
    tables: &[Table],
) -> Option<ExportError> {
    stored_formula(formula, value, sheet, at, tables).err()
}

/// Whether what a name stands for can be written.
pub fn check_name(name: &Name) -> bool {
    stored_name(name).is_some()
}

fn stored_name(name: &Name) -> Option<String> {
    stored(&name.refers_to, CellPos::new(1, 1), &[]).ok().filter(|text| is_complete(text))
}

/// A stored formula for the writer below us. Without its `=`, one that starts and ends with an array
/// constant would lose the outer braces.
pub fn excel(stored: &str) -> xl::Formula {
    xl::Formula::new(format!("={}", patch::hide(stored)))
}

/// A calculated value as rust_xlsxwriter takes it. It guesses the type from the text, so text is
/// marked for [`patch::finish`] to settle.
fn cached(value: &CellValue) -> String {
    match value {
        // A formula that reads an empty cell gives zero in Excel.
        CellValue::Blank => "0".into(),
        CellValue::Number(n) if !n.is_finite() => "#NUM!".into(),
        CellValue::Number(n) => number(*n),
        CellValue::Text(text) => format!("{}{text}", patch::TEXT_MARK),
        CellValue::Bool(true) => "TRUE".into(),
        CellValue::Bool(false) => "FALSE".into(),
        CellValue::Error { error } => match error {
            ErrorCode::Null
            | ErrorCode::Div0
            | ErrorCode::Value
            | ErrorCode::Ref
            | ErrorCode::Name
            | ErrorCode::Num
            | ErrorCode::NotAvailable => error.to_string(),
            // The file format has no names for Excel's newer errors, and Excel stores this one. It
            // also stands for the errors that are only ours, until Excel calculates the cell.
            _ => "#VALUE!".into(),
        },
    }
}

/// A value as a formula of its own. Excel reads 15 digits of a number in a formula, so a longer whole
/// number is a sum: `=12345678901234500+67`.
fn fixed(value: &CellValue) -> String {
    match value {
        CellValue::Number(n) if n.is_finite() && n.abs() >= 1e15 => {
            let head: f64 = format!("{n:.14e}").parse().expect("it is a number");
            let rest = n - head;
            let sign = if rest > 0.0 { "+" } else { "" };
            if rest == 0.0 { number(*n) } else { format!("{}{sign}{}", number(head), number(rest)) }
        }
        value => cached(value),
    }
}

/// The shortest text that reads back as the same number.
pub fn number(n: f64) -> String {
    if n == 0.0 || (1e-5..1e17).contains(&n.abs()) { n.to_string() } else { format!("{n:e}") }
}

/// How a cell looks: with its own style, or that of the first cell when it is merged with others.
pub fn look(sheet: &Sheet, book: &Book, at: CellPos) -> xl::Format {
    let first =
        sheet.merges.iter().find(|merge| merge.contains(at)).map_or(at, |merge| merge.start);
    in_font(sheet.cells.get(&first).map(|cell| cell.style.clone()).unwrap_or_default(), book)
}

/// A look in the workbook's font, unless it names another.
fn in_font(mut style: Style, book: &Book) -> xl::Format {
    if let Some((font, size)) = &book.font {
        style.font.get_or_insert_with(|| font.clone());
        style.size.get_or_insert(*size);
    }
    format(&style)
}

fn format(style: &Style) -> xl::Format {
    let mut format = changes(style);
    if style.checkbox {
        format = format.set_checkbox();
    }
    if let Some(font) = &style.font {
        format = format.set_font_name(font);
    }
    if let Some(size) = style.size {
        format = format.set_font_size(size);
    }
    if style.wrap {
        format = format.set_text_wrap();
    }
    // Excel indents only from one side, and an indent would change these two to the left.
    if style.indent > 0 && !matches!(style.align, Some(Align::Fill | Align::Justify)) {
        format = format.set_indent(style.indent);
    }
    if let Some(align) = style.align {
        format = format.set_align(match align {
            Align::Left => xl::FormatAlign::Left,
            Align::Center => xl::FormatAlign::Center,
            Align::Right => xl::FormatAlign::Right,
            Align::Fill => xl::FormatAlign::Fill,
            Align::Justify => xl::FormatAlign::Justify,
        });
    }
    if let Some(vertical) = style.vertical {
        format = format.set_align(match vertical {
            Vertical::Top => xl::FormatAlign::Top,
            Vertical::Middle => xl::FormatAlign::VerticalCenter,
            Vertical::Bottom => xl::FormatAlign::Bottom,
        });
    }
    format
}

/// The part of a style that a rule can change as well.
pub fn changes(style: &Style) -> xl::Format {
    let mut format = xl::Format::new();
    if let Some(number_format) = &style.number_format {
        format = format.set_num_format(number_format);
    }
    if let Some(color) = style.color {
        format = format.set_font_color(color);
    }
    if let Some(fill) = style.fill {
        format = format.set_background_color(fill);
    }
    if style.bold {
        format = format.set_bold();
    }
    if style.italic {
        format = format.set_italic();
    }
    if style.underline {
        format = format.set_underline(xl::FormatUnderline::Single);
    }
    if style.strike {
        format = format.set_font_strikethrough();
    }
    let border = &style.border;
    if let Some((line, color)) = border.top {
        format = format.set_border_top(drawn(line)).set_border_top_color(color);
    }
    if let Some((line, color)) = border.right {
        format = format.set_border_right(drawn(line)).set_border_right_color(color);
    }
    if let Some((line, color)) = border.bottom {
        format = format.set_border_bottom(drawn(line)).set_border_bottom_color(color);
    }
    if let Some((line, color)) = border.left {
        format = format.set_border_left(drawn(line)).set_border_left_color(color);
    }
    format
}

fn drawn(line: Line) -> xl::FormatBorder {
    match line {
        Line::Thin => xl::FormatBorder::Thin,
        Line::Medium => xl::FormatBorder::Medium,
        Line::Thick => xl::FormatBorder::Thick,
        Line::Dashed => xl::FormatBorder::Dashed,
        Line::Dotted => xl::FormatBorder::Dotted,
        Line::Double => xl::FormatBorder::Double,
    }
}

fn write_table(out: &mut xl::Worksheet, sheet: &Sheet, table: &Table) -> Result<(), ExportError> {
    let (first, last) = (table.range.start, table.range.end);
    if table.columns.len() != table.range.cols() as usize {
        return Err(ExportError::TableColumns { table: table.name.clone() });
    }
    let last_data = if table.totals { last.row - 1 } else { last.row };
    if last_data <= first.row {
        return Err(ExportError::TableRows { table: table.name.clone() });
    }
    let formula = |row, col| {
        let at = CellPos::new(row, col);
        let text = sheet.cells.get(&at)?.formula.as_ref()?;
        // A formula that cannot be stored is reported when its own cell is written.
        stored(text, at, &sheet.tables).ok()
    };
    let mut columns = Vec::new();
    for (col, name) in (first.col..).zip(&table.columns) {
        // Excel repairs a table whose header cells and column names differ.
        let at = CellPos::new(first.row, col);
        let header = sheet.cells.get(&at).filter(|cell| cell.formula.is_none());
        let same = |cell: &Cell| matches!(&cell.value, CellValue::Text(t) if t == name);
        if name.is_empty() || !header.is_some_and(same) {
            return Err(ExportError::TableHeader {
                table: table.name.clone(),
                at: at.to_string(),
                header: name.clone(),
            });
        }
        let mut column = xl::TableColumn::new().set_header(name);
        // A column is calculated when every row holds the same formula. Excel then fills it into
        // new rows. A column name with `@` in it is left out, as the writer would change it.
        if let Some(text) = formula(first.row + 1, col)
            && (first.row + 2..=last_data).all(|row| formula(row, col).as_ref() == Some(&text))
            && !text.contains('@')
        {
            column = column.set_formula(excel(&text));
        }
        if table.totals {
            let total = CellPos::new(last.row, col);
            if let Some(text) = formula(last.row, col) {
                column = column.set_total_function(total_function(table, name, text));
            } else if sheet.is_fixed_total(total) {
                let text = excel(&fixed(&sheet.cells[&total].value));
                column = column.set_total_function(xl::TableFunction::Custom(text));
            } else if let Some(CellValue::Text(label)) = sheet.cells.get(&total).map(|c| &c.value) {
                column = column.set_total_label(label);
            }
        }
        columns.push(column);
    }
    let spec = xl::Table::new()
        .set_name(&table.name)
        .set_columns(&columns)
        .set_total_row(table.totals)
        .set_banded_rows(table.banded)
        .set_style(xl::TableStyle::Light1);
    let ((row, col), (last_row, last_col)) = (at0(first), at0(last));
    out.add_table(row, col, last_row, last_col, &spec)?;
    Ok(())
}

/// Excel offers the everyday totals in a menu, so a formula that is one of them is stored by name.
fn total_function(table: &Table, column: &str, formula: String) -> xl::TableFunction {
    let mut header = String::new();
    for c in column.chars() {
        if "[]#'".contains(c) {
            header.push('\'');
        }
        header.push(c);
    }
    let read = format!(",{}[{header}])", table.name);
    let number = formula.strip_prefix("SUBTOTAL(").and_then(|rest| rest.strip_suffix(&read));
    match number {
        Some("101") => xl::TableFunction::Average,
        Some("102") => xl::TableFunction::CountNumbers,
        Some("103") => xl::TableFunction::Count,
        Some("104") => xl::TableFunction::Max,
        Some("105") => xl::TableFunction::Min,
        Some("107") => xl::TableFunction::StdDev,
        Some("109") => xl::TableFunction::Sum,
        Some("110") => xl::TableFunction::Var,
        _ => xl::TableFunction::Custom(excel(&formula)),
    }
}
