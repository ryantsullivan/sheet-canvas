//! The filters of the file's tables. Excel keeps what was chosen as the texts of the cells, as groups of
//! days or as comparisons, and hides the rows. A table gets its filters here only when they hide the very
//! rows that the file hides.

use std::collections::{BTreeMap, HashSet};

use sheet_kit::SheetKit;
use sheet_model::book::Book;
use sheet_model::calc::CellRef;
use sheet_model::cells::{Cells, Content};
use sheet_model::files::{Band, FilterValue, InputValue, Op, PivotFilter};
use sheet_model::filter::passes;
use sheet_model::reference::SheetRange;
use sheet_model::{CellPos, CellRange, CellValue, Date};
use sheet_trace::Model;

use crate::cells::FROM_1904;
use crate::xml::{Node, unescaped};

/// A table with filters: its id here, that of its sheet, and what the file says of them.
pub struct Listed {
    pub table: String,
    pub sheet: String,
    pub node: Node,
}

/// The last year that Excel has.
const MAX_YEAR: u32 = 9999;

type Saved = BTreeMap<String, BTreeMap<CellPos, CellValue>>;

/// Gives the tables their filters, and gives back the sheets of those that could not have them.
pub fn put(
    book: &mut Book,
    kit: &SheetKit,
    saved: &Saved,
    listed: Vec<Listed>,
    from_1904: bool,
) -> Vec<String> {
    if listed.is_empty() {
        return Vec::new();
    }
    let from = if from_1904 { FROM_1904 } else { 0.0 };
    let (mut done, mut left) = (Vec::new(), Vec::new());
    {
        let order: Vec<&str> = book.sheet_order();
        let cells: BTreeMap<u32, Cells> = (0..)
            .zip(&order)
            .filter(|(_, id)| listed.iter().any(|own| own.sheet == **id))
            .map(|(sheet, id)| (sheet, book.sheets[*id].cells.expand()))
            .collect();
        let value = |at: CellRef| {
            let line = cells.get(&at.sheet).and_then(|own| own.get(&at.cell));
            match line.map(|line| &line.content) {
                None | Some(Content::Blank | Content::Formula(_)) => {
                    let own = saved.get(order[at.sheet as usize]);
                    own.and_then(|own| own.get(&at.cell)).cloned().unwrap_or(CellValue::Blank)
                }
                Some(Content::Number(n)) => CellValue::Number(*n),
                Some(Content::Text(text)) => CellValue::Text(text.to_string()),
                Some(Content::Bool(is)) => CellValue::Bool(*is),
                Some(Content::Date(date)) => CellValue::Number(date.serial()),
                Some(Content::Error(error)) => CellValue::Error { error: *error },
            }
        };
        let model = Model::to_cite(book, kit, Vec::new(), value);
        for one in listed {
            let sheet = order.iter().position(|id| *id == one.sheet).map(|at| at as u32);
            let found = sheet.and_then(|sheet| filters(book, &model, sheet, &one, from));
            match found {
                Some((filters, rows)) => done.push((one, filters, rows)),
                None => left.push(book.sheet_name(&one.sheet).to_string()),
            }
        }
    }
    for (one, filters, (first, last)) in done {
        if let Some(sheet) = book.sheets.get_mut(&one.sheet) {
            let bands = std::mem::take(&mut sheet.settings.rows);
            sheet.settings.rows =
                bands.into_iter().flat_map(|band| marked(band, first, last)).collect();
        }
        if let Some(table) = book.tables.get_mut(&one.table) {
            table.filters = filters;
        }
    }
    left.dedup();
    left
}

/// The parts of a band of rows, of which those from `first` to `last` are hidden by a filter.
fn marked(band: Band, first: u32, last: u32) -> Vec<Band> {
    let Some(own) = band.rows().filter(|own| own.hidden && own.first <= last && own.last >= first)
    else {
        return vec![band];
    };
    let (from, to) = (own.first.max(first), own.last.min(last));
    let parts = [(own.first, from - 1, false), (from, to, true), (to + 1, own.last, false)];
    let parts = parts.into_iter().filter(|(from, to, _)| from <= to);
    let part = |(from, to, filtered): (u32, u32, bool)| Band {
        range: if from == to { from.to_string() } else { format!("{from}:{to}") },
        hidden: !filtered,
        filtered,
        ..band.clone()
    };
    parts.map(part).collect()
}

/// The filters of a table and its first and last row of data, when they hide what the file hides.
fn filters(
    book: &Book,
    model: &Model,
    sheet: u32,
    one: &Listed,
    from: f64,
) -> Option<(Vec<PivotFilter>, (u32, u32))> {
    let table = book.tables.get(&one.table)?;
    let range = table.range.parse::<SheetRange>().ok()?.range;
    let (first, last) = (range.start.row + 1, range.end.row - u32::from(table.totals));
    // A damaged file can say that a table goes on to the end of the sheet.
    let used = book.sheets.get(&one.sheet)?.cells.used()?.end.row;
    let rows = CellRange {
        start: CellPos::new(first, range.start.col),
        end: CellPos::new(last.min(used.max(first)), range.end.col),
    };
    let mut out: Vec<PivotFilter> = Vec::new();
    for own in one.node.all("filterColumn") {
        let col = own.whole("colId")?;
        let column = table.columns.get(col as usize)?.clone();
        let at = |row| CellRef { sheet, cell: CellPos::new(row, range.start.col + col) };
        let cells: Vec<CellRef> = (rows.start.row..=rows.end.row).map(at).collect();
        let (op, value, to) = match own.children.iter().find(|own| own.name != "extLst") {
            // A column that only hides its button filters nothing.
            None => continue,
            Some(own) if own.name == "filters" => chosen(own, model, &cells)?,
            Some(own) if own.name == "customFilters" => compared(own, model, &cells, from)?,
            _ => return None,
        };
        if out.iter().any(|own| own.column == column) {
            return None;
        }
        out.push(PivotFilter { column, op, value, to, other: Default::default() });
    }

    let bands = book.sheets.get(&one.sheet)?.settings.rows.iter().filter_map(Band::rows);
    let hidden = bands
        .filter(|own| own.hidden)
        .flat_map(|own| own.first.max(rows.start.row)..=own.last.min(rows.end.row));
    let hidden: HashSet<u32> = hidden.collect();
    // A list can have thousands of values, so each cell looks itself up.
    let lists = out.iter().map(|own| match &own.value {
        FilterValue::List(all) => Some(all.iter().map(sought).collect()),
        _ => None,
    });
    let lists: Vec<Option<HashSet<String>>> = lists.collect();
    for row in rows.start.row..=rows.end.row {
        let mut shows = true;
        for (own, list) in out.iter().zip(&lists) {
            let col = table.columns.iter().position(|name| *name == own.column)? as u32;
            let cell = CellPos::new(row, range.start.col + col);
            let value = model.value(CellRef { sheet, cell });
            shows &= match list {
                Some(list) => ways(&value).iter().any(|way| list.contains(way)),
                None => passes(own, &value)?,
            };
        }
        if shows == hidden.contains(&row) {
            return None;
        }
    }
    (!out.is_empty()).then_some((out, (first, last)))
}

/// What a value of a list looks for, and below, what finds a cell. The same as [`passes`] has it.
fn sought(value: &InputValue) -> String {
    match value {
        InputValue::Text(text) => format!("text {}", text.to_lowercase()),
        InputValue::Number(n) => format!("number {}", n + 0.0),
        InputValue::Bool(is) => format!("bool {is}"),
        InputValue::Date { date, .. } => format!("day {}", date.serial()),
    }
}

fn ways(value: &CellValue) -> Vec<String> {
    let text = |text: &str| vec![format!("text {}", text.to_lowercase())];
    match value {
        CellValue::Blank => text(""),
        CellValue::Text(own) => text(own),
        CellValue::Error { error } => text(&error.to_string()),
        CellValue::Bool(is) => vec![format!("bool {is}")],
        CellValue::Number(n) => vec![format!("number {}", n + 0.0), format!("day {}", n.floor())],
    }
}

/// The values of a column that were ticked. The file has them as the cells show them, and days as groups.
fn chosen(node: &Node, model: &Model, cells: &[CellRef]) -> Option<Comparison> {
    let texts = node.all("filter").map(|own| unescaped(own.attr("val").unwrap_or_default()));
    let texts: Vec<String> = texts.collect();
    let ticked: HashSet<String> = texts.iter().map(|own| own.trim().to_lowercase()).collect();
    let (mut found, mut seen, mut matched) = (Vec::new(), HashSet::new(), HashSet::new());

    // Whole months and years are a stretch of days here, since other days of them can still come.
    let groups = node.all("dateGroupItem").map(days).collect::<Option<Vec<_>>>()?;
    if groups.iter().any(|(first, last)| first != last) {
        let mut groups = groups;
        groups.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (first, mut last) = groups[0];
        for (from, to) in groups {
            if from > last + 1.0 {
                return None;
            }
            last = last.max(to);
        }
        if !texts.is_empty() || node.is_on("blank") {
            return None;
        }
        let day = |serial| Date::from_serial(serial).map(|own| FilterValue::One(day_of(own)));
        return Some((Op::Between, day(first)?, Some(day(last)?)));
    }
    for (day, _) in groups {
        found.push(day_of(Date::from_serial(day)?));
    }

    let (mut has_numbers, mut has_texts) = (false, false);
    for at in cells {
        let value = model.value(*at);
        has_numbers |= matches!(value, CellValue::Number(_));
        has_texts |= matches!(&value, CellValue::Text(own) if !own.is_empty());
        let shown = model.shown(*at).trim().to_lowercase();
        if shown.is_empty() || !ticked.contains(&shown) {
            continue;
        }
        matched.insert(shown);
        let own = match value {
            CellValue::Number(n) => {
                match model.is_date(*at).then(|| Date::from_serial(n)).flatten() {
                    Some(date) if !date.has_time() => day_of(date),
                    _ => InputValue::Number(n),
                }
            }
            CellValue::Text(text) => InputValue::Text(text),
            CellValue::Bool(is) => InputValue::Bool(is),
            CellValue::Error { error } => InputValue::Text(error.to_string()),
            CellValue::Blank => continue,
        };
        if seen.insert(sought(&own)) {
            found.push(own);
        }
    }
    if node.is_on("blank") {
        found.push(InputValue::Text(String::new()));
    }
    // What no row has now can come back.
    for own in texts {
        if !matched.contains(&own.trim().to_lowercase()) {
            let number = own.trim().parse::<f64>().ok().filter(|n| has_numbers && n.is_finite());
            // `1,500` beside numbers is one that a text here would not find.
            if number.is_none() && has_numbers && !has_texts {
                return None;
            }
            found.push(number.map_or(InputValue::Text(own), InputValue::Number));
        }
    }
    let value = match found.len() {
        0 => return None,
        1 => FilterValue::One(found.pop()?),
        _ => FilterValue::List(found),
    };
    Some((Op::Equal, value, None))
}

/// The first and the last day of a group of days, or nothing when it is about hours.
fn days(node: &Node) -> Option<(f64, f64)> {
    let year = node.whole("year").filter(|year| *year < MAX_YEAR)?;
    let serial = |year, month, day| Date::from_ymd(year, month, day).map(Date::serial);
    let month = node.whole("month");
    match node.attr("dateTimeGrouping")? {
        "year" => Some((serial(year, 1, 1)?, serial(year, 12, 31)?)),
        "month" => {
            let month = month?;
            let next = if month == 12 { (year + 1, 1) } else { (year, month + 1) };
            Some((serial(year, month, 1)?, serial(next.0, next.1, 1)? - 1.0))
        }
        "day" => serial(year, month?, node.whole("day")?).map(|day| (day, day)),
        _ => None,
    }
}

/// What the filters of a table say, in the same words whichever program wrote them.
pub fn said(node: &Node) -> String {
    let columns = node.all("filterColumn").map(|column| {
        let mut own: Vec<String> = Vec::new();
        for kind in &column.children {
            own.push(format!("{} {} {}", kind.name, kind.is_on("blank"), kind.is_on("and")));
            own.extend(kind.children.iter().map(|one| {
                let part = |name| one.attr(name).map(unescaped).unwrap_or_default().to_lowercase();
                let names = ["val", "operator", "year", "month", "day", "hour", "minute", "second"];
                names.map(part).join("|")
            }));
            if kind.children.is_empty() {
                let names = ["type", "val", "top", "percent", "dxfId", "iconSet", "iconId"];
                own.push(names.map(|name| kind.attr(name).unwrap_or_default()).join("|"));
            }
        }
        own.sort();
        (!own.is_empty()).then(|| format!("{:?} {own:?}", column.whole("colId")))
    });
    let mut columns: Vec<String> = columns.flatten().collect();
    columns.sort();
    columns.join("\n")
}

type Comparison = (Op, FilterValue, Option<FilterValue>);

/// One or two comparisons, as a filter here has them.
fn compared(node: &Node, model: &Model, cells: &[CellRef], from: f64) -> Option<Comparison> {
    let is_filled = |at: &&CellRef| model.value(**at) != CellValue::Blank;
    let is_date = cells.iter().find(is_filled).is_some_and(|at| model.is_date(*at));
    // A day is all of it here, and midnight in Excel. That is the same for days without a time, and
    // otherwise only for what starts or ends with the day.
    let is_timed = is_date
        && cells
            .iter()
            .any(|at| matches!(model.value(*at), CellValue::Number(n) if n.fract() != 0.0));
    let is_edge =
        |own: &Node| matches!(own.attr("operator"), Some("greaterThanOrEqual" | "lessThan"));
    if is_timed && !node.all("customFilter").all(is_edge) {
        return None;
    }
    let read = |own: &Node| {
        let value =
            literal(&unescaped(own.attr("val").unwrap_or_default()), is_date.then_some(from))?;
        Some((own.attr("operator").unwrap_or("equal").to_string(), value))
    };
    let mut all = node.all("customFilter").map(read).collect::<Option<Vec<_>>>()?;
    let one = FilterValue::One;
    if all.len() == 1 {
        let (way, value) = all.pop()?;
        let op = match way.as_str() {
            "equal" => Op::Equal,
            "notEqual" => Op::NotEqual,
            "greaterThan" => Op::Greater,
            "greaterThanOrEqual" => Op::GreaterOrEqual,
            "lessThan" => Op::Less,
            "lessThanOrEqual" => Op::LessOrEqual,
            _ => return None,
        };
        return Some((op, one(value), None));
    }
    let [(a, from), (b, to)] = <[_; 2]>::try_from(all).ok()?;
    // Either can come first.
    let is_low = |way: &str| way.starts_with("greater");
    let both = node.is_on("and");
    let ((a, from), (b, to)) = match is_low(&a) == both || a == "equal" {
        true => ((a, from), (b, to)),
        false => ((b, to), (a, from)),
    };
    // Up to a day without it is up to the day before.
    let before = |own: InputValue| match own {
        InputValue::Date { date, .. } if !date.has_time() => {
            Date::from_serial(date.serial() - 1.0).map(day_of)
        }
        _ => None,
    };
    match (both, a.as_str(), b.as_str()) {
        (true, "greaterThanOrEqual", "lessThanOrEqual") => {
            Some((Op::Between, one(from), Some(one(to))))
        }
        (true, "greaterThanOrEqual", "lessThan") => {
            Some((Op::Between, one(from), Some(one(before(to)?))))
        }
        (false, "lessThan", "greaterThan") => Some((Op::NotBetween, one(from), Some(one(to)))),
        (false, "lessThan", "greaterThanOrEqual") => {
            Some((Op::NotBetween, one(from), Some(one(before(to)?))))
        }
        (false, "equal", "equal") => Some((Op::Equal, FilterValue::List(vec![from, to]), None)),
        _ => None,
    }
}

/// What a filter of the file compares with, or nothing when it is a pattern. Next to days, a number is one
/// as well, counted from `days_from`.
fn literal(text: &str, days_from: Option<f64>) -> Option<InputValue> {
    if text.trim().is_empty() {
        return Some(InputValue::Text(String::new()));
    }
    if let Some(n) = text.trim().parse::<f64>().ok().filter(|n| n.is_finite()) {
        let date = days_from.and_then(|from| Date::from_serial(n + from));
        return Some(date.map_or(InputValue::Number(n), day_of));
    }
    match text {
        "TRUE" => return Some(InputValue::Bool(true)),
        "FALSE" => return Some(InputValue::Bool(false)),
        _ => {}
    }
    let (mut out, mut chars) = (String::new(), text.chars());
    while let Some(c) = chars.next() {
        match c {
            '*' | '?' => return None,
            '~' => out.extend(chars.next()),
            c => out.push(c),
        }
    }
    Some(InputValue::Text(out))
}

fn day_of(date: Date) -> InputValue {
    InputValue::Date { date, other: Default::default() }
}
