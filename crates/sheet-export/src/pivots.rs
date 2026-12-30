//! Writes PivotTables, which rust_xlsxwriter does not have, as parts of their own.
//!
//! A PivotTable is three parts: its definition (which column goes where, and what it shows), a cache
//! definition (where its rows come from, and the values of each column) and the cache's records (a copy
//! of the rows). Excel shows what the cells of the sheet hold until it refreshes the table, which these
//! ask for when the file opens. A definition that does not agree with its cache makes Excel repair the
//! file, so everything is worked out here from the cells of the source, and compared with the cells
//! that the result stands in.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;

use sheet_model::files::Aggregate;
use sheet_model::numfmt::NumberFormat;
use sheet_model::{CellPos, CellRange, CellValue, Date};

use crate::book::{Book, PivotTable, Sheet, Table};
use crate::patch::attribute;
use crate::xlsx::{ExportError, number};

/// The longest text that Excel takes for an item, a caption or a name here.
const LONGEST: usize = 255;
/// How a group without a value reads, here and in Excel.
pub const BLANK: &str = "(blank)";
const TOTAL: &str = "Total";
/// The first and the last day that a cache can hold. Excel counts a day too many before the first.
const DAYS: std::ops::Range<f64> = 61.0..2_958_466.0;
/// The Excel that these parts are written as: 2016, the first with everything they use.
const VERSION: u8 = 6;

const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const LINKS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PACKAGE: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const NEWER: &str = "http://schemas.microsoft.com/office/spreadsheetml/2009/9/main";
pub const HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";

/// What a column of the source holds.
struct Column<'a> {
    name: &'a str,
    cells: Vec<&'a CellValue>,
    /// Whether its numbers are days.
    dates: bool,
    /// The different values, for a column that is grouped by or that holds text, and the one of each cell.
    items: Option<(Vec<&'a CellValue>, Vec<usize>)>,
}

/// A PivotTable that agrees with the cells of the workbook.
struct Ready<'a> {
    pivot: &'a PivotTable,
    columns: Vec<Column<'a>>,
    /// The items of each field in the order they are shown, by the column of the field.
    shown: BTreeMap<usize, Vec<usize>>,
    /// The groups of each row, as places in `shown`.
    rows: Vec<Vec<usize>>,
    /// The cells it covers in Excel, with the row of captions that column groups bring along.
    range: CellRange,
}

/// Texts that differ only in case are one item, as they are one group.
fn fold(text: &str) -> String {
    text.to_uppercase().to_lowercase()
}

fn key(value: &CellValue) -> String {
    match value {
        CellValue::Blank => String::new(),
        CellValue::Number(n) => format!("n{}", (n + 0.0).to_bits()),
        CellValue::Bool(b) => format!("b{b}"),
        CellValue::Text(text) => format!("t{}", fold(text)),
        CellValue::Error { error } => format!("e{}", error.as_str()),
    }
}

/// The order of groups: numbers, texts, yes and no, and those without a value last.
fn in_order(a: &CellValue, b: &CellValue) -> std::cmp::Ordering {
    let rank = |value: &CellValue| match value {
        CellValue::Number(_) => 0,
        CellValue::Text(_) => 1,
        CellValue::Bool(_) => 2,
        CellValue::Error { .. } => 3,
        CellValue::Blank => 4,
    };
    match (a, b) {
        (CellValue::Number(a), CellValue::Number(b)) => a.total_cmp(b),
        (CellValue::Text(a), CellValue::Text(b)) => fold(a).cmp(&fold(b)),
        (CellValue::Bool(a), CellValue::Bool(b)) => a.cmp(b),
        _ => rank(a).cmp(&rank(b)),
    }
}

fn too_long(text: &str) -> bool {
    text.encode_utf16().count() > LONGEST
}

/// The rows of a table without its header and its totals.
fn body(table: &Table) -> CellRange {
    let CellRange { start, end } = table.range;
    let last = end.row - u32::from(table.totals);
    CellRange { start: CellPos::new(start.row + 1, start.col), end: CellPos::new(last, end.col) }
}

fn read<'a>(sheet: &'a Sheet, table: &'a Table, grouped: &HashSet<usize>) -> Vec<Column<'a>> {
    const NOTHING: &CellValue = &CellValue::Blank;
    let rows = body(table);
    let column = |(i, name): (usize, &'a String)| {
        let at = |row| CellPos::new(row, rows.start.col + i as u32);
        let cells = (rows.start.row..=rows.end.row).map(|row| sheet.cells.get(&at(row)));
        let held: Vec<_> = cells.collect();
        let mut formats: HashMap<Option<&str>, bool> = HashMap::new();
        let mut is_day = |format: Option<&'a str>| {
            *formats.entry(format).or_insert_with(|| {
                format.is_some_and(|code| NumberFormat::parse(code).is_ok_and(|f| f.is_date()))
            })
        };
        // Days beside anything else but nothing are written as numbers.
        let mut others = held.iter().flatten().filter(|cell| cell.value != CellValue::Blank);
        let dates = others.clone().next().is_some()
            && others.all(|cell| match cell.value {
                CellValue::Number(n) => {
                    DAYS.contains(&n) && is_day(cell.style.number_format.as_deref())
                }
                _ => false,
            });
        let cells: Vec<&CellValue> =
            held.iter().map(|cell| cell.map_or(NOTHING, |cell| &cell.value)).collect();
        let is_plain =
            |value: &&CellValue| matches!(value, CellValue::Number(_) | CellValue::Blank);
        let items = (grouped.contains(&i) || !cells.iter().all(is_plain)).then(|| {
            let (mut all, mut places) = (Vec::new(), HashMap::new());
            let place = |value: &&'a CellValue| {
                *places.entry(key(value)).or_insert_with(|| {
                    all.push(*value);
                    all.len() - 1
                })
            };
            let each = cells.iter().map(place).collect();
            (all, each)
        });
        Column { name, cells, dates, items }
    };
    table.columns.iter().enumerate().map(column).collect()
}

/// Why Excel would group or count a column in another way than we do, if it would.
fn unlike(column: &Column, grouped: bool) -> Option<&'static str> {
    let kinds: HashSet<_> =
        column.cells.iter().map(|value| std::mem::discriminant(*value)).collect();
    let has = |kind: &CellValue| kinds.contains(&std::mem::discriminant(kind));
    let is_empty = |value: &&CellValue| matches!(value, CellValue::Text(text) if text.is_empty());
    let whole = |value: &&CellValue| !matches!(value, CellValue::Number(n) if n.fract() != 0.0);
    let long = |value: &&CellValue| matches!(value, CellValue::Text(text) if too_long(text));
    if column.cells.iter().any(|value| matches!(value, CellValue::Error { .. })) {
        Some("a column it reads has an error")
    } else if column.cells.iter().any(is_empty) {
        // Excel tells a cell with an empty text from one with nothing.
        Some("a column it reads has a formula that gives an empty text")
    } else if !grouped {
        None
    } else if kinds.len() > 1 + usize::from(has(&CellValue::Blank)) {
        Some("a column it groups by has values of different kinds")
    } else if column.dates && !column.cells.iter().all(whole) {
        Some("a column it groups by has times")
    } else if column.cells.iter().any(long) {
        Some("a column it groups by has a text of more than 255 characters")
    } else if column.cells.iter().any(|v| matches!(v, CellValue::Text(t) if fold(t) == BLANK)) {
        Some("a column it groups by has the text (blank)")
    } else {
        None
    }
}

/// How a group reads in the cells of the result.
fn is_shown(item: &CellValue, cell: Option<&CellValue>) -> bool {
    match (item, cell) {
        (CellValue::Blank, Some(CellValue::Text(text))) => text == BLANK,
        (item, Some(cell)) => key(item) == key(cell),
        (_, None) => false,
    }
}

fn ready<'a>(
    book: &'a Book,
    sheet: &'a Sheet,
    pivot: &'a PivotTable,
) -> Result<Ready<'a>, &'static str> {
    let is_source = |table: &&Table| fold(&table.name) == fold(&pivot.source);
    let source =
        book.sheets.iter().find_map(|sheet| Some((sheet, sheet.tables.iter().find(is_source)?)));
    let (from, table) = source.ok_or("its source is not a table in the file")?;
    let fields = pivot.rows.iter().chain(&pivot.across);
    let mut grouped = HashSet::new();
    if fields.clone().any(|field| !grouped.insert(field.column)) {
        return Err("it groups by one column twice");
    }
    let width = table.columns.len();
    let used = grouped.iter().copied().chain(pivot.values.iter().map(|value| value.column));
    if used.clone().any(|column| column >= width) {
        return Err("it reads a column that its source does not have");
    }
    let columns = read(from, table, &grouped);
    if let Some(why) = used.clone().find_map(|at| unlike(&columns[at], grouped.contains(&at))) {
        return Err(why);
    }
    let not_number =
        |column: &Column| column.cells.iter().any(|value| !matches!(value, CellValue::Number(_)));
    let picks = |how| matches!(how, Aggregate::Min | Aggregate::Max | Aggregate::Average);
    if pivot.values.is_empty() {
        return Err("it has no values");
    } else if pivot.values.iter().any(|value| value.how == Aggregate::Distinct) {
        return Err("Excel counts different values only with its data model");
    } else if pivot.values.iter().any(|one| picks(one.how) && not_number(&columns[one.column])) {
        // Excel shows something else for a group without numbers.
        return Err(
            "it shows the average, the least or the most of a column with more than numbers",
        );
    } else if pivot.across.is_some() && (pivot.values.len() > 1 || pivot.rows.is_empty()) {
        return Err("Excel lays out its columns in another way");
    } else if pivot.rows.is_empty() && pivot.values.len() < 2 {
        return Err("it is a single number");
    } else if pivot.sort.is_some_and(|(value, _)| value >= pivot.values.len())
        || pivot.sort.is_some() && pivot.rows.len() != 1
    {
        // Ours sorts all rows together, and Excel each group by itself.
        return Err("Excel sorts the groups of several fields in another way");
    }

    // A caption that another column has as its name makes Excel refuse to refresh.
    let names: Vec<String> = columns.iter().map(|column| fold(column.name)).collect();
    let mut captions = HashSet::new();
    for field in fields.clone() {
        let caption = fold(&field.label);
        let other = names.iter().enumerate().any(|(i, name)| i != field.column && *name == caption);
        if caption.trim().is_empty() || other || !captions.insert(caption) {
            return Err("one of its headers is the name of another column");
        }
    }
    let labels = fields.map(|field| &field.label).chain(pivot.values.iter().map(|v| &v.label));
    if labels.chain([&pivot.name]).any(|label| too_long(label) || label.is_empty()) {
        return Err("its name or one of its headers is empty or longer than 255 characters");
    }

    let CellRange { start, end } = pivot.range;
    let cell =
        |row: u32, col: u32| sheet.cells.get(&CellPos::new(row, col)).map(|cell| &cell.value);
    let items = |column: usize| &columns[column].items.as_ref().expect("it is grouped").0;
    let mut shown = BTreeMap::new();
    for column in &grouped {
        let all = items(*column);
        let mut order: Vec<usize> = (0..all.len()).collect();
        order.sort_by(|a, b| in_order(all[*a], all[*b]));
        if pivot.sort.is_some() && pivot.rows[0].column == *column {
            // In the order of the cells, which the values have sorted.
            let rows = start.row + 1..=end.row;
            let places: HashMap<String, u32> =
                rows.filter_map(|row| Some((key(cell(row, start.col)?), row))).collect();
            let blank = CellValue::Text(BLANK.into());
            order.sort_by_cached_key(|item| {
                let shown = if *all[*item] == CellValue::Blank { &blank } else { all[*item] };
                places.get(&key(shown)).copied().unwrap_or(u32::MAX)
            });
        }
        shown.insert(*column, order);
    }
    let places: BTreeMap<usize, Vec<usize>> = shown
        .iter()
        .map(|(column, order)| {
            let mut places = vec![0; order.len()];
            order.iter().enumerate().for_each(|(place, item)| places[*item] = place);
            (*column, places)
        })
        .collect();
    let group = |row: usize| -> Vec<usize> {
        let place = |field: &crate::book::PivotLabel| {
            let (_, each) = columns[field.column].items.as_ref().expect("it is grouped");
            places[&field.column][each[row]]
        };
        pivot.rows.iter().map(place).collect()
    };
    let mut rows: Vec<Vec<usize>> = (0..body(table).rows() as usize).map(group).collect();
    rows.sort_unstable();
    rows.dedup();

    // The cells have to show just these groups, or the file would change as soon as it is opened.
    let label = |row: &[usize], i: usize| {
        let column = pivot.rows[i].column;
        items(column)[shown[&column][row[i]]]
    };
    let is_total = pivot.totals && !pivot.rows.is_empty();
    let tall = 1 + rows.len() + usize::from(is_total);
    let wide = pivot.rows.len()
        + match &pivot.across {
            Some(field) => shown[&field.column].len() + usize::from(pivot.totals),
            None => pivot.values.len(),
        };
    let is_same = |(at, row): (u32, &Vec<usize>)| {
        (0..row.len()).all(|i| is_shown(label(row, i), cell(at, start.col + i as u32)))
    };
    if (pivot.range.rows() as usize, pivot.range.cols() as usize) != (tall, wide)
        || !(start.row + 1..).zip(&rows).all(is_same)
    {
        return Err("its cells do not show the groups that its source has now");
    }
    if pivot.across.is_some() && start.row == 1 {
        return Err("Excel needs a free row above it");
    }
    let range = pivot.excel_range();
    let mut met = sheet.tables.iter().map(|table| table.range).chain(sheet.merges.iter().copied());
    if met.any(|other| other.overlaps(&range)) {
        return Err("it stands in a table or in merged cells");
    }
    let is_it = |other: &PivotTable| fold(&other.name) == fold(&pivot.name);
    if sheet.pivots.iter().any(|other| !is_it(other) && other.excel_range().overlaps(&range)) {
        return Err("another PivotTable covers some of its cells");
    }
    if book.sheets.iter().flat_map(|sheet| &sheet.pivots).filter(|other| is_it(other)).count() > 1 {
        return Err("another PivotTable has its name");
    }
    Ok(Ready { pivot, columns, shown, rows, range })
}

/// Why Excel cannot hold `pivot` on the sheet at `sheet`, if it cannot.
pub fn check_pivot(book: &Book, sheet: usize, pivot: &PivotTable) -> Option<&'static str> {
    ready(book, book.sheets.get(sheet)?, pivot).err()
}

/// A day, or a moment of it, as a cache holds one.
fn moment(serial: f64) -> String {
    let seconds = (serial.fract() * 86_400.0).round() as u32;
    let day = serial.floor() + f64::from(seconds / 86_400);
    let (year, month, day) = Date::from_serial(day).map_or((1900, 3, 1), Date::ymd);
    let (hour, minute, second) = (seconds % 86_400 / 3600, seconds % 3600 / 60, seconds % 60);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}")
}

fn item(value: &CellValue, dates: bool) -> String {
    match value {
        CellValue::Blank => "<m/>".into(),
        CellValue::Number(n) if dates => format!("<d v=\"{}\"/>", moment(*n)),
        CellValue::Number(n) => format!("<n v=\"{}\"/>", number(*n)),
        CellValue::Bool(b) => format!("<b v=\"{}\"/>", u8::from(*b)),
        CellValue::Text(text) => format!("<s v=\"{}\"/>", attribute(text)),
        // The format has no names for the newer errors.
        CellValue::Error { error } => match error.as_str() {
            known @ ("#NULL!" | "#DIV/0!" | "#VALUE!" | "#REF!" | "#NAME?" | "#NUM!" | "#N/A") => {
                format!("<e v=\"{known}\"/>")
            }
            _ => "<e v=\"#VALUE!\"/>".into(),
        },
    }
}

/// What kinds of values a column has, in the words of the format. What it does not say has a default,
/// and Excel writes only what differs from that.
fn kinds(column: &Column) -> String {
    let numbers = || {
        column.cells.iter().filter_map(|value| match value {
            CellValue::Number(n) => Some(*n),
            _ => None,
        })
    };
    let blank = column.cells.iter().any(|value| **value == CellValue::Blank);
    let has_number = numbers().next().is_some();
    let has_text =
        column.cells.iter().any(|v| !matches!(v, CellValue::Blank | CellValue::Number(_)));
    let least = numbers().fold(f64::INFINITY, f64::min);
    let most = numbers().fold(f64::NEG_INFINITY, f64::max);
    let mut out = String::new();
    if !blank && !has_text {
        out.push_str(" containsSemiMixedTypes=\"0\"");
    }
    if !has_text && (column.dates || !has_number) {
        out.push_str(" containsNonDate=\"0\"");
    }
    if column.dates {
        out.push_str(" containsDate=\"1\"");
    }
    if !has_text {
        out.push_str(" containsString=\"0\"");
    }
    if blank {
        out.push_str(" containsBlank=\"1\"");
    }
    if has_text && has_number {
        out.push_str(" containsMixedTypes=\"1\"");
    }
    if column.dates {
        let (least, most) = (moment(least), moment(most));
        let _ = write!(out, " minDate=\"{least}\" maxDate=\"{most}\"");
    } else if has_number {
        out.push_str(" containsNumber=\"1\"");
        if numbers().all(|n| n.fract() == 0.0) {
            out.push_str(" containsInteger=\"1\"");
        }
        let _ = write!(out, " minValue=\"{}\" maxValue=\"{}\"", number(least), number(most));
    }
    if column.cells.iter().any(|value| matches!(value, CellValue::Text(t) if too_long(t))) {
        out.push_str(" longText=\"1\"");
    }
    out
}

/// The number format that a cell has in the file, by its number there.
struct Formats {
    /// The format of each entry in the list of styles.
    styles: Vec<u32>,
}

impl Formats {
    fn read(styles: &str) -> Self {
        let list = styles.split_once("<cellXfs").map_or("", |(_, after)| after);
        let list = list.split("</cellXfs>").next().unwrap_or_default();
        let each = list.split("<xf ").skip(1);
        Self { styles: each.map(|xf| value_of(xf, "numFmtId").unwrap_or(0)).collect() }
    }

    fn of(&self, sheet: &str, at: CellPos) -> u32 {
        let tag = sheet.split_once(&format!("<c r=\"{at}\"")).map(|(_, after)| after);
        let style = tag.and_then(|tag| value_of::<usize>(tag.split('>').next()?, "s"));
        style.and_then(|style| self.styles.get(style).copied()).unwrap_or(0)
    }
}

/// The number in an attribute of the tag that `text` starts in.
fn value_of<T: std::str::FromStr>(text: &str, name: &str) -> Option<T> {
    let text = format!(" {}", text.split('>').next()?);
    text.split_once(&format!(" {name}=\""))?.1.split('"').next()?.parse().ok()
}

impl Ready<'_> {
    fn cache(&self, records: &str, format: &dyn Fn(usize) -> u32) -> String {
        let mut out = format!(
            "{HEAD}<pivotCacheDefinition xmlns=\"{MAIN}\" xmlns:r=\"{LINKS}\" r:id=\"{records}\" \
             refreshOnLoad=\"1\" createdVersion=\"{VERSION}\" refreshedVersion=\"{VERSION}\" \
             minRefreshableVersion=\"3\" recordCount=\"{}\"><cacheSource type=\"worksheet\">\
             <worksheetSource name=\"{}\"/></cacheSource><cacheFields count=\"{}\">",
            self.columns[0].cells.len(),
            attribute(&self.pivot.source),
            self.columns.len(),
        );
        for (i, column) in self.columns.iter().enumerate() {
            let (name, kinds) = (attribute(column.name), kinds(column));
            let _ = write!(out, "<cacheField name=\"{name}\" numFmtId=\"{}\">", format(i));
            match &column.items {
                Some((items, _)) => {
                    let _ = write!(out, "<sharedItems{kinds} count=\"{}\">", items.len());
                    items.iter().for_each(|value| out.push_str(&item(value, column.dates)));
                    out.push_str("</sharedItems>");
                }
                None => {
                    let _ = write!(out, "<sharedItems{kinds}/>");
                }
            }
            out.push_str("</cacheField>");
        }
        out + "</cacheFields></pivotCacheDefinition>"
    }

    fn records(&self) -> String {
        let count = self.columns[0].cells.len();
        let mut out = format!(
            "{HEAD}<pivotCacheRecords xmlns=\"{MAIN}\" xmlns:r=\"{LINKS}\" count=\"{count}\">"
        );
        for row in 0..count {
            out.push_str("<r>");
            for column in &self.columns {
                match &column.items {
                    Some((_, places)) => {
                        let _ = write!(out, "<x v=\"{}\"/>", places[row]);
                    }
                    None => out.push_str(&item(column.cells[row], column.dates)),
                }
            }
            out.push_str("</r>");
        }
        out + "</pivotCacheRecords>"
    }

    /// The names of its values. No column of the source, nor another header, can have the same one, so
    /// one that does gets a space at its end, as people do by hand.
    fn values(&self) -> Vec<String> {
        let mut taken: HashSet<String> = self.columns.iter().map(|c| fold(c.name)).collect();
        let fields = self.pivot.rows.iter().chain(&self.pivot.across);
        taken.extend(fields.map(|field| fold(&field.label)));
        let mut out = Vec::new();
        for value in &self.pivot.values {
            let mut name = value.label.clone();
            while !taken.insert(fold(&name)) {
                name.push(' ');
            }
            out.push(name);
        }
        out
    }

    fn table(&self, cache: usize, format: &dyn Fn(CellPos) -> u32) -> String {
        let pivot = self.pivot;
        let CellRange { start, end } = pivot.range;
        let labels = pivot.rows.len() as u32;
        let first = |col: u32| CellPos::new(start.row + 1, start.col + col);
        let totals = if pivot.totals { "" } else { " rowGrandTotals=\"0\" colGrandTotals=\"0\"" };
        // Ours shows a sum over nothing as zero, also where a group has rows without a value. An average
        // over no rows shows nothing, and only column groups can lack rows.
        let is_sum = |how| matches!(how, Aggregate::Sum | Aggregate::Count | Aggregate::Share);
        let is_zero = pivot.across.is_none() || is_sum(pivot.values[0].how);
        let missing = if is_zero { " missingCaption=\"0\"" } else { "" };
        let mut out = format!(
            "{HEAD}<pivotTableDefinition xmlns=\"{MAIN}\" name=\"{}\" cacheId=\"{cache}\" \
             applyNumberFormats=\"0\" applyBorderFormats=\"0\" applyFontFormats=\"0\" \
             applyPatternFormats=\"0\" applyAlignmentFormats=\"0\" applyWidthHeightFormats=\"1\" \
             dataCaption=\"Values\" grandTotalCaption=\"{TOTAL}\"{missing} \
             updatedVersion=\"{VERSION}\" minRefreshableVersion=\"3\"{totals} itemPrintTitles=\"1\" \
             createdVersion=\"{VERSION}\" indent=\"0\" compact=\"0\" compactData=\"0\" \
             multipleFieldFilters=\"0\" customListSort=\"0\">",
            attribute(&pivot.name),
        );
        // Several values have their names in the header row itself. Column groups need one more row.
        let (header, data) = match pivot.across {
            Some(_) => (1, 2),
            None if pivot.values.len() > 1 => (0, 1),
            None => (1, 1),
        };
        let _ = write!(
            out,
            "<location ref=\"{}\" firstHeaderRow=\"{header}\" firstDataRow=\"{data}\" \
             firstDataCol=\"{labels}\"/><pivotFields count=\"{}\">",
            self.range,
            self.columns.len(),
        );
        for i in 0..self.columns.len() {
            self.field(&mut out, i, &|col| format(first(col)));
        }
        out.push_str("</pivotFields>");

        if labels > 0 {
            let _ = write!(out, "<rowFields count=\"{labels}\">");
            for field in &pivot.rows {
                let _ = write!(out, "<field x=\"{}\"/>", field.column);
            }
            out.push_str("</rowFields>");
        }
        let total = pivot.totals && labels > 0;
        let _ = write!(out, "<rowItems count=\"{}\">", self.rows.len() + usize::from(total));
        let mut before: &[usize] = &[];
        for row in &self.rows {
            let same = row.iter().zip(before).take_while(|(a, b)| a == b).count();
            out.push_str(&if same > 0 { format!("<i r=\"{same}\">") } else { "<i>".into() });
            row[same..].iter().for_each(|place| out.push_str(&index(*place)));
            out.push_str("</i>");
            before = row;
        }
        if total {
            out.push_str("<i t=\"grand\"><x/></i>");
        }
        out.push_str("</rowItems>");

        match &pivot.across {
            Some(field) => {
                let groups = self.shown[&field.column].len();
                let count = groups + usize::from(pivot.totals);
                let _ = write!(
                    out,
                    "<colFields count=\"1\"><field x=\"{}\"/></colFields><colItems count=\"{count}\">",
                    field.column
                );
                (0..groups).for_each(|place| {
                    let _ = write!(out, "<i>{}</i>", index(place));
                });
                if pivot.totals {
                    out.push_str("<i t=\"grand\"><x/></i>");
                }
            }
            None if pivot.values.len() > 1 => {
                let count = pivot.values.len();
                let _ = write!(
                    out,
                    "<colFields count=\"1\"><field x=\"-2\"/></colFields><colItems count=\"{count}\">\
                     <i><x/></i>"
                );
                (1..count).for_each(|i| {
                    let _ = write!(out, "<i i=\"{i}\"><x v=\"{i}\"/></i>");
                });
            }
            None => out.push_str("<colItems count=\"1\"><i/>"),
        }
        out.push_str("</colItems>");

        let _ = write!(out, "<dataFields count=\"{}\">", pivot.values.len());
        for (i, (value, name)) in (0..).zip(pivot.values.iter().zip(self.values())) {
            let how = match value.how {
                Aggregate::Sum | Aggregate::Distinct => "",
                Aggregate::Share => " showDataAs=\"percentOfTotal\"",
                Aggregate::Count => " subtotal=\"count\"",
                Aggregate::Average => " subtotal=\"average\"",
                Aggregate::Min => " subtotal=\"min\"",
                Aggregate::Max => " subtotal=\"max\"",
            };
            let col = if pivot.across.is_some() { end.col - start.col } else { labels + i };
            let _ = write!(
                out,
                "<dataField name=\"{}\" fld=\"{}\"{how} baseField=\"0\" baseItem=\"0\"",
                attribute(&name),
                value.column
            );
            match format(first(col)) {
                0 => {}
                id => {
                    let _ = write!(out, " numFmtId=\"{id}\"");
                }
            }
            out.push_str("/>");
        }
        out.push_str("</dataFields>");
        let _ = write!(
            out,
            "<pivotTableStyleInfo name=\"PivotStyleLight16\" showRowHeaders=\"1\" \
             showColHeaders=\"1\" showRowStripes=\"0\" showColStripes=\"0\" showLastColumn=\"1\"/>\
             <extLst><ext uri=\"{{962EF5D1-5CA2-4c93-8EF4-DBF5C05439D2}}\" xmlns:x14=\"{NEWER}\">\
             <x14:pivotTableDefinition hideValuesRow=\"1\"/></ext></extLst></pivotTableDefinition>"
        );
        out
    }

    fn field(&self, out: &mut String, column: usize, format: &dyn Fn(u32) -> u32) {
        let pivot = self.pivot;
        let row = pivot.rows.iter().position(|field| field.column == column);
        let across = pivot.across.as_ref().filter(|field| field.column == column);
        out.push_str("<pivotField");
        let field = row.map(|at| &pivot.rows[at]).or(across);
        if let Some(field) = field.filter(|field| field.label != self.columns[column].name) {
            let _ = write!(out, " name=\"{}\"", attribute(&field.label));
        }
        if row.is_some() {
            out.push_str(" axis=\"axisRow\"");
        } else if across.is_some() {
            out.push_str(" axis=\"axisCol\"");
        }
        if pivot.values.iter().any(|value| value.column == column) {
            out.push_str(" dataField=\"1\"");
        }
        if let Some(id) = row.map(|at| format(at as u32)).filter(|id| *id != 0) {
            let _ = write!(out, " numFmtId=\"{id}\"");
        }
        out.push_str(" compact=\"0\" outline=\"0\" showAll=\"0\"");
        let sort = pivot.sort.filter(|_| row.is_some());
        if field.is_some() {
            let down = sort.is_some_and(|(_, down)| down);
            let _ = write!(out, " sortType=\"{}\"", if down { "descending" } else { "ascending" });
        }
        out.push_str(" defaultSubtotal=\"0\"");
        let Some(shown) = self.shown.get(&column) else {
            out.push_str("/>");
            return;
        };
        let _ = write!(out, "><items count=\"{}\">", shown.len());
        shown.iter().for_each(|item| {
            let _ = write!(out, "<item x=\"{item}\"/>");
        });
        out.push_str("</items>");
        if let Some((value, _)) = sort {
            // The field of the values has the number of -2.
            let _ = write!(
                out,
                "<autoSortScope><pivotArea dataOnly=\"0\" outline=\"0\" fieldPosition=\"0\">\
                 <references count=\"1\"><reference field=\"4294967294\" count=\"1\" selected=\"0\">\
                 <x v=\"{value}\"/></reference></references></pivotArea></autoSortScope>"
            );
        }
        if row.is_some_and(|at| at + 1 < pivot.rows.len()) {
            // Repeats the label of an outer group on each of its rows, as ours does.
            let _ = write!(
                out,
                "<extLst><ext uri=\"{{2946ED86-A175-432a-8AC1-64E0C546D7DE}}\" xmlns:x14=\"{NEWER}\">\
                 <x14:pivotField fillDownLabels=\"1\"/></ext></extLst>"
            );
        }
        out.push_str("</pivotField>");
    }
}

/// A place in a list, where nothing stands for the first.
fn index(place: usize) -> String {
    if place == 0 { "<x/>".into() } else { format!("<x v=\"{place}\"/>") }
}

/// The parts that PivotTables and comments add to a package, by name, and what they add to those it has.
#[derive(Default)]
pub struct Parts {
    pub new: Vec<(String, String)>,
    /// Text to put before the end of a part, by the part and its last tag.
    added: BTreeMap<String, String>,
}

impl Parts {
    /// `part` reads a part that the package has.
    pub fn of(
        book: &Book,
        mut part: impl FnMut(&str) -> Result<String, ExportError>,
    ) -> Result<Self, ExportError> {
        let mut parts = Self::default();
        if book.sheets.iter().all(|sheet| sheet.pivots.is_empty()) {
            return Ok(parts);
        }
        let formats = Formats::read(&part("xl/styles.xml")?);
        let mut caches = String::new();
        let mut n = 0;
        for (i, sheet) in book.sheets.iter().enumerate() {
            let own = match sheet.pivots.is_empty() {
                true => continue,
                false => part(&sheet_part(i))?,
            };
            let mut links = String::new();
            for pivot in &sheet.pivots {
                let ready = ready(book, sheet, pivot)
                    .map_err(|why| ExportError::Pivot { pivot: pivot.name.clone(), why })?;
                n += 1;
                let is_source = |table: &&Table| fold(&table.name) == fold(&pivot.source);
                let (from, table) = (0..)
                    .zip(&book.sheets)
                    .find_map(|(i, sheet)| Some((i, sheet.tables.iter().find(is_source)?)))
                    .expect("it was found to be ready");
                let source = part(&sheet_part(from))?;
                let start = body(table).start;
                let column = |i: usize| {
                    let filled =
                        ready.columns[i].cells.iter().position(|v| **v != CellValue::Blank);
                    let row = start.row + filled.unwrap_or(0) as u32;
                    formats.of(&source, CellPos::new(row, start.col + i as u32))
                };
                let (cache, records) =
                    (format!("pivotCacheDefinition{n}"), format!("pivotCacheRecords{n}"));
                let folder = "xl/pivotCache";
                parts.add_own(format!("{folder}/{cache}.xml"), ready.cache("rId1", &column));
                let rels = rels("pivotCacheRecords", &format!("{records}.xml"));
                parts.new.push((format!("{folder}/_rels/{cache}.xml.rels"), rels));
                parts.add_own(format!("{folder}/{records}.xml"), ready.records());
                let table = ready.table(n, &|at| formats.of(&own, at));
                parts.add_own(format!("xl/pivotTables/pivotTable{n}.xml"), table);
                let to = rels_to_cache(&cache);
                parts.new.push((format!("xl/pivotTables/_rels/pivotTable{n}.xml.rels"), to));
                let _ = write!(caches, "<pivotCache cacheId=\"{n}\" r:id=\"rIdPivot{n}\"/>");
                let target = format!("pivotCache/{cache}.xml");
                let link = link(&format!("rIdPivot{n}"), "pivotCacheDefinition", &target);
                parts.extend_by("xl/_rels/workbook.xml.rels", &link);
                let target = format!("../pivotTables/pivotTable{n}.xml");
                links.push_str(&self::link(&format!("rIdPivot{n}"), "pivotTable", &target));
            }
            parts.extend_by(&format!("xl/worksheets/_rels/sheet{}.xml.rels", i + 1), &links);
        }
        parts.extend_by("xl/workbook.xml", &format!("<pivotCaches>{caches}</pivotCaches>"));
        Ok(parts)
    }

    fn add_own(&mut self, name: String, xml: String) {
        let kind = name.rsplit('/').next().unwrap_or_default().trim_end_matches(".xml");
        let kind = kind.trim_end_matches(|c: char| c.is_ascii_digit());
        let of = format!("application/vnd.openxmlformats-officedocument.spreadsheetml.{kind}+xml");
        self.add(name, &of, xml);
    }

    pub fn add(&mut self, name: String, of: &str, xml: String) {
        let told = format!("<Override PartName=\"/{name}\" ContentType=\"{of}\"/>");
        self.extend_by("[Content_Types].xml", &told);
        self.new.push((name, xml));
    }

    /// Remembers what a part gets before its last tag.
    pub fn extend_by(&mut self, part: &str, text: &str) {
        self.added.entry(part.into()).or_default().push_str(text);
    }

    pub fn touches(&self, part: &str) -> bool {
        self.added.contains_key(part)
    }

    /// Puts what is new into a part that the package has, before its last tag.
    pub fn extend(&mut self, part: &str, mut xml: String) -> String {
        if let Some(added) = self.added.remove(part) {
            let end = xml.rfind("</").unwrap_or(xml.len());
            xml.insert_str(end, &added);
        }
        xml
    }

    /// The parts to add, once every part that the package has was extended.
    pub fn finish(self) -> Vec<(String, String)> {
        // A sheet without charts, tables or notes has no list of links yet.
        let lists = self.added.into_iter().map(|(name, links)| (name, relations(&links)));
        lists.chain(self.new).collect()
    }
}

fn sheet_part(index: usize) -> String {
    format!("xl/worksheets/sheet{}.xml", index + 1)
}

fn link(id: &str, kind: &str, target: &str) -> String {
    format!("<Relationship Id=\"{id}\" Type=\"{LINKS}/{kind}\" Target=\"{target}\"/>")
}

fn relations(links: &str) -> String {
    format!("{HEAD}<Relationships xmlns=\"{PACKAGE}\">{links}</Relationships>")
}

fn rels(kind: &str, target: &str) -> String {
    relations(&link("rId1", kind, target))
}

fn rels_to_cache(cache: &str) -> String {
    rels("pivotCacheDefinition", &format!("../pivotCache/{cache}.xml"))
}
