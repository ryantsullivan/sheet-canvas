//! What Excel saved: every cell's formula and cached value, read without the engine under test so
//! that a fault in its importer shows up as a mismatch instead of hiding one.

use std::collections::{BTreeMap, HashMap};
use std::io::{Cursor, Read};
use std::path::Path;

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use sheet_model::formula;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Blank,
    Number(f64),
    Text(String),
    Bool(bool),
    Error(String),
}

impl std::fmt::Display for Value {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Value::Blank => write!(f, "(blank)"),
            Value::Number(n) => write!(f, "{n}"),
            Value::Text(t) => write!(f, "{t:?}"),
            Value::Bool(b) => write!(f, "{}", if *b { "TRUE" } else { "FALSE" }),
            Value::Error(e) => write!(f, "{e}"),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Cell {
    pub value: Value,
    /// The formula that produced the value, without `=`. A cell filled by an array formula or a
    /// spill carries the formula of its anchor.
    pub formula: Option<String>,
    /// What the cell itself holds as a formula, for the engine to run. None for a value, and for a
    /// cell that an array formula or a spill fills.
    pub entered: Option<String>,
    /// Whether that formula may give an array. In any other one, Excel takes a single value from a
    /// range where a function wants one, and shows an `@` there. The file does not have the `@`.
    pub array: bool,
}

#[derive(Default)]
pub struct Sheet {
    pub name: String,
    pub tables: Vec<Table>,
    /// Keyed by (row, column), both from 1.
    pub cells: BTreeMap<(i32, i32), Cell>,
    /// Every row that does not show, whoever hid it.
    pub hidden: Vec<i32>,
    /// The first and last row of a filter in use on the sheet itself.
    pub filter: Option<(i32, i32)>,
}

impl Sheet {
    /// Whether a filter hides the row. The file does not say so, only that the row is hidden, but
    /// while a filter is in use Excel takes every hidden row in it for the filter's.
    pub fn filters_out(&self, row: i32) -> bool {
        let filters = self.tables.iter().filter_map(|t| t.filter).chain(self.filter);
        self.hidden.contains(&row) && filters.into_iter().any(|(a, b)| (a..=b).contains(&row))
    }
}

/// What the file says about the program that calculated it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Origin {
    pub application: String,
    pub app_version: String,
    /// The calculation engine that last recalculated the workbook. Excel writes its own number.
    pub calc_id: String,
    /// When the workbook was last saved, as written in the file (UTC).
    pub modified: String,
}

pub struct Table {
    pub name: String,
    /// Its corners as (row, column), header and totals included.
    pub range: ((i32, i32), (i32, i32)),
    pub columns: Vec<String>,
    pub header: bool,
    pub totals: bool,
    /// The first and last row of its filter, when that is in use.
    pub filter: Option<(i32, i32)>,
}

pub struct Name {
    pub name: String,
    pub formula: String,
    /// The position in [`Workbook::sheets`] of the sheet it is limited to.
    pub sheet: Option<usize>,
}

pub struct Workbook {
    pub sheets: Vec<Sheet>,
    pub names: Vec<Name>,
    pub origin: Origin,
}

/// `BC12` as (12, 55).
pub fn parse_address(address: &str) -> Option<(i32, i32)> {
    let digits = address.find(|c: char| c.is_ascii_digit())?;
    let column = address[..digits]
        .bytes()
        .try_fold(0i32, |n, b| b.is_ascii_uppercase().then(|| n * 26 + i32::from(b - b'A') + 1))?;
    Some((address[digits..].parse().ok()?, column))
}

pub fn address(row: i32, column: i32) -> String {
    let mut n = column;
    let mut letters = Vec::new();
    while n > 0 {
        letters.push(b'A' + ((n - 1) % 26) as u8);
        n = (n - 1) / 26;
    }
    letters.reverse();
    format!("{}{row}", String::from_utf8_lossy(&letters))
}

type Archive = zip::ZipArchive<Cursor<Vec<u8>>>;

fn part(zip: &mut Archive, name: &str) -> Result<String> {
    let mut out = String::new();
    zip.by_name(name)?.read_to_string(&mut out)?;
    Ok(out)
}

fn attr(e: &BytesStart, name: &str) -> Option<String> {
    e.attributes().flatten().find_map(|a| {
        (a.key.as_ref() == name).then(|| {
            quick_xml::escape::unescape(&a.value).map_or(a.value.to_string(), |s| s.into_owned())
        })
    })
}

/// Walks a part, calling `on` with each event and the text gathered since the last tag.
fn walk(xml: &str, mut on: impl FnMut(&Event, &str) -> Result<()>) -> Result<()> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().expand_empty_elements = true;
    let mut text = String::new();
    loop {
        match reader.read_event()? {
            Event::Eof => return Ok(()),
            Event::Text(t) => text.push_str(&t),
            Event::CData(t) => text.push_str(&t),
            Event::GeneralRef(r) => {
                let entity = format!("&{};", &*r);
                text.push_str(&quick_xml::escape::unescape(&entity)?);
            }
            event @ (Event::Start(_) | Event::End(_)) => {
                on(&event, &text)?;
                text.clear();
            }
            _ => {}
        }
    }
}

/// The text of the first `tag` element, whatever its namespace prefix.
fn tag_text(xml: &str, tag: &str) -> String {
    let mut found = None;
    let _ = walk(xml, |event, text| {
        if let Event::End(e) = event
            && e.local_name().as_ref() == tag
            && found.is_none()
        {
            found = Some(text.to_string());
        }
        Ok(())
    });
    found.unwrap_or_default()
}

/// Excel writes characters XML can't hold as `_x000D_`.
fn unescape_x(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find("_x") {
        let code = rest.get(i + 2..i + 6);
        let ends = rest.get(i + 6..i + 7) == Some("_");
        match code.and_then(|c| u32::from_str_radix(c, 16).ok()) {
            Some(c) if ends => {
                out.push_str(&rest[..i]);
                out.push(char::from_u32(c).unwrap_or('\u{fffd}'));
                rest = &rest[i + 7..];
            }
            _ => {
                out.push_str(&rest[..i + 2]);
                rest = &rest[i + 2..];
            }
        }
    }
    out + rest
}

fn shared_strings(xml: &str) -> Result<Vec<String>> {
    let mut strings = Vec::new();
    let mut current = String::new();
    let mut phonetic = false;
    walk(xml, |event, text| {
        match event {
            Event::Start(e) => match e.local_name().as_ref() {
                "si" => current.clear(),
                "rPh" => phonetic = true,
                _ => {}
            },
            Event::End(e) => match e.local_name().as_ref() {
                "t" if !phonetic => current.push_str(&unescape_x(text)),
                "rPh" => phonetic = false,
                "si" => strings.push(std::mem::take(&mut current)),
                _ => {}
            },
            _ => {}
        }
        Ok(())
    })?;
    Ok(strings)
}

/// Errors newer than the file format are saved as `#VALUE!` with a pointer to the real one. Gives the
/// error for each value of a cell's `vm` attribute, counted from 1.
fn rich_errors(zip: &mut Archive) -> Result<Vec<Option<&'static str>>> {
    let Ok(metadata) = part(zip, "xl/metadata.xml") else {
        return Ok(Vec::new());
    };
    let values = part(zip, "xl/richData/rdrichvalue.xml").unwrap_or_default();
    let shapes = part(zip, "xl/richData/rdrichvaluestructure.xml").unwrap_or_default();

    // Where each shape of rich value keeps its error type.
    let mut positions: Vec<Option<usize>> = Vec::new();
    let mut key = 0;
    walk(&shapes, |event, _| {
        if let Event::Start(e) = event {
            match e.local_name().as_ref() {
                "s" => {
                    positions.push(None);
                    key = 0;
                }
                "k" => {
                    if attr(e, "n").as_deref() == Some("errorType") {
                        *positions.last_mut().ok_or("a key outside a structure")? = Some(key);
                    }
                    key += 1;
                }
                _ => {}
            }
        }
        Ok(())
    })?;
    let mut errors = Vec::new();
    let (mut wanted, mut field) = (None, 0);
    walk(&values, |event, text| {
        match event {
            Event::Start(e) if e.local_name().as_ref() == "rv" => {
                let shape = attr(e, "s").and_then(|s| s.parse::<usize>().ok());
                wanted = shape.and_then(|s| positions.get(s).copied().flatten());
                field = 0;
                errors.push(None);
            }
            Event::End(e) if e.local_name().as_ref() == "v" => {
                if wanted == Some(field) {
                    *errors.last_mut().ok_or("a value outside a rich value")? = match text {
                        "8" => Some("#SPILL!"),
                        "13" => Some("#CALC!"),
                        _ => None,
                    };
                }
                field += 1;
            }
            _ => {}
        }
        Ok(())
    })?;

    // `vm` counts the entries of valueMetadata, which point at the rich values in between.
    let mut pointers: Vec<usize> = Vec::new();
    let mut found = Vec::new();
    let mut in_values = false;
    walk(&metadata, |event, _| {
        match event {
            Event::Start(e) => match e.local_name().as_ref() {
                "rvb" => pointers.push(attr(e, "i").unwrap_or_default().parse()?),
                "valueMetadata" => in_values = true,
                "rc" if in_values => {
                    let v: usize = attr(e, "v").unwrap_or_default().parse()?;
                    let value = pointers.get(v).and_then(|&i| errors.get(i));
                    found.push(value.copied().flatten());
                }
                _ => {}
            },
            Event::End(e) if e.local_name().as_ref() == "valueMetadata" => in_values = false,
            _ => {}
        }
        Ok(())
    })?;
    Ok(found)
}

/// A row and a column, both counted from 1.
type Position = (i32, i32);

fn read_sheet(
    xml: &str,
    name: &str,
    strings: &[String],
    rich: &[Option<&'static str>],
) -> Result<Sheet> {
    let mut sheet = Sheet { name: name.to_string(), ..Sheet::default() };
    let mut shared: HashMap<String, (Position, String)> = HashMap::new();
    let mut arrays: Vec<(Position, Position, String)> = Vec::new();
    let (mut at, mut kind) = ((0, 0), String::new());
    let mut rich_error = None;
    let mut value: Option<String> = None;
    let mut formula: Option<String> = None;
    let mut entered: Option<String> = None;
    let mut filter = None;
    let (mut f_kind, mut f_ref, mut f_si) = (None, None, None);
    walk(xml, |event, text| {
        match event {
            Event::Start(e) => match e.local_name().as_ref() {
                "row" => {
                    let row = attr(e, "r").and_then(|r| r.parse().ok());
                    at = (row.unwrap_or(at.0 + 1), 0);
                    if attr(e, "hidden").is_some_and(|h| h == "1" || h == "true") {
                        sheet.hidden.push(at.0);
                    }
                }
                "autoFilter" => filter = rows_of(&attr(e, "ref").unwrap_or_default()),
                "filterColumn" => sheet.filter = filter,
                "c" => {
                    at = attr(e, "r").and_then(|r| parse_address(&r)).unwrap_or((at.0, at.1 + 1));
                    kind = attr(e, "t").unwrap_or_default();
                    let vm = attr(e, "vm").and_then(|v| v.parse::<usize>().ok());
                    rich_error = vm.and_then(|v| rich.get(v.checked_sub(1)?).copied().flatten());
                    (value, formula, entered) = (None, None, None);
                    f_kind = None;
                }
                "f" => (f_kind, f_ref, f_si) = (attr(e, "t"), attr(e, "ref"), attr(e, "si")),
                _ => {}
            },
            Event::End(e) => match e.local_name().as_ref() {
                "f" => {
                    let mut body = text.to_string();
                    // A cell that a spill fills has an empty formula.
                    let mut own = (!body.is_empty()).then(|| body.clone());
                    if let (Some("shared"), Some(si)) = (f_kind.as_deref(), &f_si) {
                        if body.is_empty() {
                            if let Some((from, first)) = shared.get(si) {
                                let moved = (i64::from(at.0 - from.0), i64::from(at.1 - from.1));
                                body = formula::shift(first, moved.0, moved.1);
                                own = Some(body.clone());
                            }
                        } else {
                            shared.insert(si.clone(), (at, body.clone()));
                        }
                    }
                    if let (Some("array"), Some(area)) = (f_kind.as_deref(), &f_ref) {
                        let (from, to) = area.split_once(':').unwrap_or((area, area));
                        if let (Some(from), Some(to)) = (parse_address(from), parse_address(to)) {
                            arrays.push((from, to, body.clone()));
                        }
                    }
                    formula = Some(body);
                    entered = own;
                }
                "v" => value = Some(text.to_string()),
                "t" => value = Some(value.take().unwrap_or_default() + text),
                "c" => {
                    let value = match (kind.as_str(), value.take()) {
                        (_, None) => Value::Blank,
                        ("s", Some(v)) => Value::Text(
                            strings.get(v.parse::<usize>()?).cloned().unwrap_or_default(),
                        ),
                        ("str" | "inlineStr", Some(v)) => Value::Text(unescape_x(&v)),
                        ("b", Some(v)) => Value::Bool(v == "1"),
                        ("e", Some(v)) => Value::Error(rich_error.map_or(v, String::from)),
                        (_, Some(v)) => Value::Number(v.trim().parse()?),
                    };
                    let (formula, entered) = (formula.take(), entered.take());
                    let array = f_kind.as_deref() == Some("array");
                    sheet.cells.insert(at, Cell { value, formula, entered, array });
                }
                _ => {}
            },
            _ => {}
        }
        Ok(())
    })?;
    for (from, to, body) in arrays {
        for (at, cell) in sheet.cells.range_mut((from.0, 0)..=(to.0, i32::MAX)) {
            if (from.1..=to.1).contains(&at.1)
                && cell.formula.as_deref().unwrap_or_default().is_empty()
            {
                cell.formula = Some(body.clone());
            }
        }
    }
    Ok(sheet)
}

/// The first and last row of a range such as `A1:F44`.
fn rows_of(area: &str) -> Option<(i32, i32)> {
    let (from, to) = area.split_once(':').unwrap_or((area, area));
    Some((parse_address(from)?.0, parse_address(to)?.0))
}

/// A table's definition.
fn read_table(xml: &str) -> Result<Option<Table>> {
    let mut table: Option<Table> = None;
    let mut filter = None;
    walk(xml, |event, _| {
        if let Event::Start(e) = event {
            match e.local_name().as_ref() {
                "table" => {
                    let area = attr(e, "ref").unwrap_or_default();
                    let (from, to) = area.split_once(':').unwrap_or((&area, &area));
                    let on = |name, usual| attr(e, name).map_or(usual, |n| n != "0");
                    if let (Some(from), Some(to)) = (parse_address(from), parse_address(to)) {
                        table = Some(Table {
                            name: unescape_x(&attr(e, "displayName").unwrap_or_default()),
                            range: (from, to),
                            columns: Vec::new(),
                            header: on("headerRowCount", true),
                            totals: on("totalsRowCount", false),
                            filter: None,
                        });
                    }
                }
                "autoFilter" => filter = rows_of(&attr(e, "ref").unwrap_or_default()),
                "filterColumn" => {
                    if let Some(table) = &mut table {
                        table.filter = filter;
                    }
                }
                "tableColumn" => {
                    if let Some(table) = &mut table {
                        table.columns.push(unescape_x(&attr(e, "name").unwrap_or_default()));
                    }
                }
                _ => {}
            }
        }
        Ok(())
    })?;
    Ok(table)
}

/// The tables on a sheet, found through the sheet's relationships.
fn read_tables(zip: &mut Archive, sheet: &str) -> Result<Vec<Table>> {
    let (folder, file) = sheet.rsplit_once('/').ok_or("a sheet outside a folder")?;
    let Ok(rels) = part(zip, &format!("{folder}/_rels/{file}.rels")) else {
        return Ok(Vec::new());
    };
    let mut targets = Vec::new();
    walk(&rels, |event, _| {
        if let Event::Start(e) = event
            && attr(e, "Type").is_some_and(|t| t.ends_with("/table"))
        {
            targets.extend(attr(e, "Target"));
        }
        Ok(())
    })?;
    let mut tables = Vec::new();
    for target in targets {
        let file = target.rsplit('/').next().unwrap_or_default();
        tables.extend(read_table(&part(zip, &format!("xl/tables/{file}"))?)?);
    }
    Ok(tables)
}

/// A relationship target as a part name.
fn resolve(target: &str) -> String {
    match target.strip_prefix('/') {
        Some(absolute) => absolute.to_string(),
        None => format!("xl/{target}"),
    }
}

pub fn read(path: &Path) -> Result<Workbook> {
    let mut zip = zip::ZipArchive::new(Cursor::new(std::fs::read(path)?))?;
    let workbook = part(&mut zip, "xl/workbook.xml")?;
    let mut targets = HashMap::new();
    walk(&part(&mut zip, "xl/_rels/workbook.xml.rels")?, |event, _| {
        if let Event::Start(e) = event
            && let (Some(id), Some(target)) = (attr(e, "Id"), attr(e, "Target"))
        {
            targets.insert(id, target);
        }
        Ok(())
    })?;
    let strings = part(&mut zip, "xl/sharedStrings.xml")
        .map_or_else(|_| Ok(Vec::new()), |xml| shared_strings(&xml))?;
    let rich = rich_errors(&mut zip)?;
    let app = part(&mut zip, "docProps/app.xml").unwrap_or_default();
    let core = part(&mut zip, "docProps/core.xml").unwrap_or_default();
    let mut origin = Origin {
        application: tag_text(&app, "Application"),
        app_version: tag_text(&app, "AppVersion"),
        modified: tag_text(&core, "modified"),
        calc_id: String::new(),
    };
    let mut listed = Vec::new();
    // Name, what it stands for, and the sheet it is limited to, counted among all sheets.
    let mut defined: Vec<(String, String, Option<usize>)> = Vec::new();
    let mut defining = (None, None);
    walk(&workbook, |event, text| {
        match event {
            Event::Start(e) => match e.local_name().as_ref() {
                "sheet" => listed.push((attr(e, "name"), attr(e, "r:id"))),
                "calcPr" => origin.calc_id = attr(e, "calcId").unwrap_or_default(),
                "definedName" => {
                    let sheet = attr(e, "localSheetId").and_then(|s| s.parse().ok());
                    defining = (attr(e, "name"), sheet);
                }
                _ => {}
            },
            Event::End(e) if e.local_name().as_ref() == "definedName" => {
                if let (Some(name), sheet) = std::mem::take(&mut defining) {
                    defined.push((name, text.to_string(), sheet));
                }
            }
            _ => {}
        }
        Ok(())
    })?;
    let mut sheets = Vec::new();
    // Chart sheets hold no cells, so positions among the sheets kept differ.
    let mut positions = HashMap::new();
    for (i, (name, id)) in listed.into_iter().enumerate() {
        let (Some(name), Some(target)) = (name, id.and_then(|id| targets.get(&id))) else {
            continue;
        };
        if target.contains("worksheets/") {
            let file = resolve(target);
            let xml = part(&mut zip, &file)?;
            let mut sheet = read_sheet(&xml, &name, &strings, &rich)?;
            sheet.tables = read_tables(&mut zip, &file)?;
            positions.insert(i, sheets.len());
            sheets.push(sheet);
        }
    }
    // Excel's own names, such as a print area, are never used in a formula.
    let names = defined
        .into_iter()
        .filter(|(name, _, _)| !name.starts_with("_xlnm."))
        .map(|(name, formula, sheet)| {
            let sheet = sheet.and_then(|i: usize| positions.get(&i).copied());
            Name { name, formula, sheet }
        })
        .collect();
    Ok(Workbook { sheets, names, origin })
}
