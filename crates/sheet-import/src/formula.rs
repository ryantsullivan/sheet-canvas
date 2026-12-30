//! Turns the formula text an Excel file stores into the text a person types.
//!
//! | Stored                        | Typed                                            |
//! | ----------------------------- | ------------------------------------------------ |
//! | `_xlfn.XLOOKUP(…)`            | `XLOOKUP(…)`                                     |
//! | `_xlfn.LET(_xlpm.x,1,_xlpm.x)`| `LET(x,1,x)`                                     |
//! | `Orders[[#This Row],[Units]]` | `[@Units]` in the table, `Orders[@Units]` beside |
//! | `_xlfn.SINGLE(A1:A9)`         | `@A1:A9`                                         |
//! | `_xlfn.ANCHORARRAY(A1)`       | `A1#`                                            |
//! | `A1:A9*2`, not as an array    | `@A1:A9*2`                                       |

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;

use sheet_model::formula::{enclosed_len, escaped_column};
use sheet_model::reference::is_name;
use sheet_trace::parse::{Expr, Kind, Op, Sheets, TableRef, TableRows, parse};

use crate::takes::{Takes, gives_many, takes};

/// Marks that only the file has, before the words they belong to.
const MARKS: [&str; 6] = ["_xlfn.", "_xlws.", "_xlpm.", "_xleta.", "_xlbgnm.", "[0]!"];

/// What the names of a workbook stand for, as far as formulas need to know here.
#[derive(Debug, Default)]
pub struct Names {
    /// Whether each name can be more than one cell, by its lower case name and the sheet it belongs to.
    many: HashMap<(Option<usize>, String), bool>,
    /// New names, by the lower case ones of the file that a workbook cannot have.
    renamed: BTreeMap<String, String>,
    /// Every name in use, in lower case.
    taken: HashSet<String>,
}

impl Names {
    pub fn add(&mut self, name: &str, sheet: Option<usize>, formula: &str) {
        let is_many = parse(formula).map_or(true, |read| fills(&read, true) || is_area(&read));
        self.many.insert((sheet, name.to_lowercase()), is_many);
    }

    /// The name to use for one of the file. Excel takes letters of any language, and a workbook only
    /// plain ones. None when there is no name to make of it.
    pub fn plain(&mut self, name: &str) -> Option<String> {
        if is_name(name) {
            self.taken.insert(name.to_lowercase());
            return Some(name.to_string());
        }
        if let Some(own) = self.renamed.get(&name.to_lowercase()) {
            return Some(own.clone());
        }
        let own = spelled(name);
        let numbered = (2..100).map(|n| format!("{own}_{n}"));
        let mut all = std::iter::once(own.clone()).chain(numbered);
        let own = all.find(|own| is_name(own) && !self.taken.contains(&own.to_lowercase()))?;
        self.taken.insert(own.to_lowercase());
        self.renamed.insert(name.to_lowercase(), own.clone());
        Some(own)
    }

    /// The new name of one that could not stay.
    pub fn renamed(&self, name: &str) -> Option<&str> {
        if self.renamed.is_empty() {
            return None;
        }
        self.renamed.get(&name.to_lowercase()).map(String::as_str)
    }

    /// A table's name stands for its rows.
    pub fn add_table(&mut self, name: &str) {
        self.many.insert((None, name.to_lowercase()), true);
    }

    fn is_many(&self, name: &str, sheet: Option<usize>) -> bool {
        let name = name.to_lowercase();
        let own = self.many.get(&(sheet, name.clone()));
        own.or_else(|| self.many.get(&(None, name))).copied().unwrap_or(false)
    }
}

/// A word in plain letters, as close to `name` as they allow.
pub(crate) fn spelled(name: &str) -> String {
    let plain = |c: char| match c {
        'à'..='ã' | 'å' | 'ā' | 'ă' | 'ą' => "a",
        'À'..='Ã' | 'Å' | 'Ā' | 'Ă' | 'Ą' => "A",
        'ä' | 'æ' => "ae",
        'Ä' | 'Æ' => "Ae",
        'ç' | 'ć' | 'č' => "c",
        'Ç' | 'Ć' | 'Č' => "C",
        'è'..='ë' | 'ē' | 'ę' | 'ě' => "e",
        'È'..='Ë' | 'Ē' | 'Ę' | 'Ě' => "E",
        'ì'..='ï' | 'ī' | 'ı' => "i",
        'Ì'..='Ï' | 'Ī' | 'İ' => "I",
        'ł' => "l",
        'Ł' => "L",
        'ñ' | 'ń' | 'ň' => "n",
        'Ñ' | 'Ń' | 'Ň' => "N",
        'ö' | 'ø' | 'œ' => "oe",
        'Ö' | 'Ø' | 'Œ' => "Oe",
        'ò'..='õ' | 'ō' | 'ő' => "o",
        'Ò'..='Õ' | 'Ō' | 'Ő' => "O",
        'ř' => "r",
        'Ř' => "R",
        'ß' => "ss",
        'ś' | 'š' | 'ş' => "s",
        'Ś' | 'Š' | 'Ş' => "S",
        'ü' => "ue",
        'Ü' => "Ue",
        'ù'..='û' | 'ū' | 'ů' | 'ű' => "u",
        'Ù'..='Û' | 'Ū' | 'Ů' | 'Ű' => "U",
        'ý' | 'ÿ' => "y",
        'Ý' => "Y",
        'ź' | 'ż' | 'ž' => "z",
        'Ź' | 'Ż' | 'Ž' => "Z",
        _ => "_",
    };
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '_' | '.') {
            out.push(c);
        } else {
            out.push_str(plain(c));
        }
    }
    if out.bytes().all(|b| b == b'_') { "Name".into() } else { out }
}

/// Whether an array formula can give more than the cell it was entered in.
fn spreads(expr: &Expr, sheet: Option<usize>, names: &Names) -> bool {
    let inside = |expr: &Expr| spreads(expr, sheet, names);
    match &expr.kind {
        Kind::Single(_) => false,
        Kind::Name { sheets: None, name } => names.is_many(name, sheet),
        Kind::Call { name, args } => {
            gives(name, args)
                || args.iter().enumerate().any(|(at, arg)| {
                    matches!(takes(name, at), Takes::One | Takes::Same) && inside(arg)
                })
        }
        Kind::Array(_) => true,
        _ => is_area(expr) || expr.children().into_iter().any(inside),
    }
}

/// Whether a formula can give more than one value once its ranges are cut to one, because of an array
/// written in it or, with `calls`, of a function that can give many.
fn fills(expr: &Expr, calls: bool) -> bool {
    match &expr.kind {
        Kind::Array(_) => true,
        Kind::Call { name, args } => {
            calls && gives(name, args)
                || args.iter().enumerate().any(|(at, arg)| {
                    matches!(takes(name, at), Takes::One | Takes::Same) && fills(arg, calls)
                })
        }
        Kind::Single(_) => false,
        _ => expr.children().into_iter().any(|child| fills(child, calls)),
    }
}

/// Whether a call can give more than one value or cell.
fn gives(name: &str, args: &[Expr]) -> bool {
    match name {
        "INDEX" => !is_one_of(args),
        "OFFSET" => !is_one_moved(args),
        // The numbers of the rows or columns of a range, one for each.
        "ROW" | "COLUMN" => args.first().is_some_and(|arg| match &arg.kind {
            Kind::Area(area) if name == "ROW" => area.range().rows() > 1,
            Kind::Area(area) => area.range().cols() > 1,
            Kind::Table(table) if name == "ROW" => !is_one_line(table),
            Kind::Call { name, args } => gives(name, args) || name == "INDIRECT",
            Kind::Missing => false,
            _ => is_area(arg),
        }),
        name => gives_many(name),
    }
}

fn is_area(expr: &Expr) -> bool {
    match &expr.kind {
        Kind::Area(area) => !area.is_cell(),
        Kind::Table(table) => !is_one_cell(table),
        Kind::Binary(Op::Range | Op::Intersection | Op::Union, ..) | Kind::Spill(_) => true,
        Kind::Name { .. } => true,
        _ => false,
    }
}

fn is_one_cell(table: &TableRef) -> bool {
    table.columns.as_ref().is_some_and(|(from, to)| from == to) && is_one_line(table)
}

fn is_one_line(table: &TableRef) -> bool {
    let is_line =
        |rows: &TableRows| matches!(rows, TableRows::This | TableRows::Headers | TableRows::Totals);
    matches!(&table.rows[..], [rows] if is_line(rows))
}

/// Whether an `INDEX` is sure to give one cell: a place for each side of the range, none of which can
/// be the zero that stands for all of them.
fn is_one_of(args: &[Expr]) -> bool {
    let Some((from, places)) = args.split_first() else { return true };
    let is_place = |arg: &Expr| match &arg.kind {
        Kind::Number(n) => *n >= 1.0,
        Kind::Call { name, .. } => {
            matches!(name.as_str(), "MATCH" | "XMATCH" | "ROW" | "ROWS" | "COLUMN" | "COLUMNS")
        }
        _ => false,
    };
    let is_line = match &from.kind {
        Kind::Area(area) => {
            let range = area.range();
            range.rows() == 1 || range.cols() == 1
        }
        Kind::Table(table) => table.columns.as_ref().is_some_and(|(from, to)| from == to),
        _ => false,
    };
    places.len() >= if is_line { 1 } else { 2 } && places.iter().all(is_place)
}

/// Whether an `OFFSET` gives one cell: it starts from one and has no size.
fn is_one_moved(args: &[Expr]) -> bool {
    let sizes = args.iter().skip(3);
    let is_one = |arg: &Expr| matches!(arg.kind, Kind::Missing) || arg.kind == Kind::Number(1.0);
    matches!(args.first().map(|arg| &arg.kind), Some(Kind::Area(area)) if area.is_cell()) && {
        sizes
    }
    .all(is_one)
}

/// Where a formula stands, for what its text leaves out.
#[derive(Clone, Copy, Debug)]
pub struct At<'a> {
    /// The sheet's place in the workbook.
    pub sheet: Option<usize>,
    /// The name of the table around it.
    pub table: Option<&'a str>,
    /// Whether it works on whole ranges, as an array formula does.
    pub array: bool,
}

/// An array formula of the older kind that was entered in one cell. It shows its first value and leaves
/// the cells around it alone.
pub fn typed_in_one(stored: &str, at: At, names: &Names) -> String {
    let whole = typed(stored, At { array: true, ..at }, names);
    let is_many = parse(&whole).is_ok_and(|read| spreads(&read, at.sheet, names));
    if is_many { format!("=@({})", &whole[1..]) } else { whole }
}

/// A formula as a person types it, starting with `=`, from the text in the file.
pub fn typed(stored: &str, at: At, names: &Names) -> String {
    let plain = format!("={}", unmarked(stored.trim_start_matches('=')));
    let Ok(read) = parse(&plain) else { return plain };
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    read.each(&mut |part| spell(part, &plain, at, names, &mut edits));
    if !at.array {
        let mut marks = Vec::new();
        mark(&read, Takes::One, at.sheet, names, &mut marks);
        if fills(&read, false) {
            // An array written in it is worked out whole, and the cell shows its first value.
            let is_call = matches!(read.kind, Kind::Call { .. });
            // The call can have its sign already, for what it gives.
            marks.retain(|(range, _)| !(is_call && *range == (1..1)));
            marks.insert(0, (1..1, if is_call { "@" } else { "@(" }.into()));
            marks.extend((!is_call).then(|| (plain.len()..plain.len(), ")".into())));
        }
        edits.extend(marks);
    }
    let mut out = plain.clone();
    // From the end on, so that the places before stay where they are.
    edits.sort_by_key(|(range, _)| (range.start, range.end));
    for (range, text) in edits.into_iter().rev() {
        out.replace_range(range, &text);
    }
    out
}

/// Whether a formula reads another workbook, as `[1]Sheet1!A1` or `'[1]My sheet'!A1`.
pub fn is_outside(stored: &str) -> bool {
    let mut rest = stored;
    while let Some(c) = rest.chars().next() {
        let len = enclosed_len(rest);
        let part = &rest[..len.unwrap_or(c.len_utf8())];
        let after = &rest[part.len()..];
        let is_book = |text: &str| {
            let number = text.strip_prefix('[').and_then(|text| text.split_once(']'));
            number.is_some_and(|(n, _)| {
                n.bytes().all(|b| b.is_ascii_digit()) && !n.is_empty() && n != "0"
            })
        };
        let goes_on = |c: char| c == '!' || c.is_alphanumeric() || c == '_';
        if c == '\'' && is_book(&part[1..]) && after.starts_with('!')
            || c == '[' && is_book(part) && after.starts_with(goes_on)
        {
            return true;
        }
        rest = after;
        // `Table1[1]` names a column. Its bracket follows a word.
        if c.is_alphanumeric() || matches!(c, '_' | '.' | '\\') {
            let end = rest.find(|c: char| !(c.is_alphanumeric() || "_.\\".contains(c)));
            rest = &rest[end.unwrap_or(rest.len())..];
            if rest.starts_with('[') {
                rest = &rest[enclosed_len(rest).unwrap_or(1)..];
            }
        }
    }
    false
}

/// Takes out the marks that only the file has, and puts in quotes that it leaves out.
pub fn unmarked(stored: &str) -> String {
    let mut out = String::with_capacity(stored.len());
    let mut rest = stored;
    let mut in_word = false;
    while let Some(c) = rest.chars().next() {
        let mark = MARKS.iter().find(|mark| {
            !in_word && rest.get(..mark.len()).is_some_and(|text| text.eq_ignore_ascii_case(mark))
        });
        if let Some(mark) = mark {
            rest = &rest[mark.len()..];
            continue;
        }
        if c == '!' {
            // Excel leaves out the quotes around a sheet's name with letters of any language.
            let is_word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '.');
            let start = out.trim_end_matches(is_word).len();
            if !out[start..].is_ascii() {
                out.insert(start, '\'');
                out.push('\'');
            }
        }
        let len = enclosed_len(rest).unwrap_or(c.len_utf8());
        out.push_str(&rest[..len]);
        in_word = c.is_alphanumeric() || matches!(c, '_' | '.' | '\\');
        rest = &rest[len..];
    }
    out
}

/// Writes what the file spells out the way a person does.
fn spell(part: &Expr, text: &str, at: At, names: &Names, edits: &mut Vec<(Range<usize>, String)>) {
    match &part.kind {
        Kind::Call { name, args } if name == "SINGLE" || name == "ANCHORARRAY" => {
            let ([arg], Some(open)) = (&args[..], text[part.span.clone()].find('(')) else {
                return;
            };
            let (start, end) = (part.span.start, part.span.end);
            let head = start..start + open + 1;
            let is_plain = matches!(
                arg.kind,
                Kind::Area(_) | Kind::Name { .. } | Kind::Table(_) | Kind::Call { .. }
            );
            let (before, after) = match (name == "SINGLE", is_plain) {
                (true, true) => ("@", ""),
                (true, false) => ("@(", ")"),
                (false, true) => ("", "#"),
                (false, false) => return,
            };
            edits.push((head, before.into()));
            edits.push((end - 1..end, after.into()));
        }
        Kind::Name { name, .. } => {
            let start = part.span.end - name.len();
            let new = names.renamed(name).filter(|_| text[start..].starts_with(name.as_str()));
            edits.extend(new.map(|new| (start..part.span.end, new.to_string())));
        }
        Kind::Call { name, .. } if names.renamed(name).is_some() => {
            let len = text[part.span.clone()].find('(').unwrap_or(0);
            let new = names.renamed(name).unwrap_or_default();
            edits.push((part.span.start..part.span.start + len, new.to_string()));
        }
        Kind::Table(table) if table.rows == [TableRows::This] => {
            let is_own = match (&table.table, at.table) {
                (Some(name), Some(own)) => name.eq_ignore_ascii_case(own),
                (None, _) => true,
                _ => false,
            };
            let name = table.table.as_deref().filter(|_| !is_own).unwrap_or_default();
            let name = names.renamed(name).unwrap_or(name);
            let columns = match &table.columns {
                None => String::new(),
                Some((from, to)) if from == to => {
                    let is_word = from.chars().all(|c| c.is_alphanumeric() || c == '_');
                    let own = escaped_column(from);
                    if is_word { own } else { format!("[{own}]") }
                }
                Some((from, to)) => {
                    format!("[{}]:[{}]", escaped_column(from), escaped_column(to))
                }
            };
            edits.push((part.span.clone(), format!("{name}[@{columns}]")));
        }
        Kind::Table(TableRef { table: Some(name), .. }) => {
            let own = part.span.start..part.span.start + name.len();
            let new = names.renamed(name).filter(|_| text.get(own.clone()) == Some(name));
            edits.extend(new.map(|new| (own, new.to_string())));
        }
        _ => {}
    }
}

/// Puts `@` before each part that gives many cells where one value is wanted.
fn mark(
    part: &Expr,
    wants: Takes,
    sheet: Option<usize>,
    names: &Names,
    edits: &mut Vec<(Range<usize>, String)>,
) {
    let mut single = |brackets: bool| {
        if wants == Takes::One {
            let Range { start, end } = part.span;
            edits.push((start..start, if brackets { "@(" } else { "@" }.into()));
            if brackets {
                edits.push((end..end, ")".into()));
            }
        }
    };
    // What a sign works on is worked out, so only an argument that takes everything keeps its ranges.
    let inside = if wants == Takes::Whole { Takes::Whole } else { Takes::One };
    match &part.kind {
        Kind::Area(area) if !area.is_cell() => single(false),
        Kind::Name { sheets: None, name } if names.is_many(name, sheet) => single(false),
        Kind::Table(table) if !is_one_cell(table) => single(false),
        Kind::Binary(Op::Range | Op::Intersection, ..) => single(true),
        Kind::Binary(Op::Union, ..) | Kind::Single(_) | Kind::Spill(_) | Kind::Array(_) => {}
        Kind::Call { name, .. } if name == "SINGLE" || name == "ANCHORARRAY" => {}
        Kind::Call { name, args } => {
            if gives(name, args) {
                single(false);
            }
            for (at, arg) in args.iter().enumerate() {
                let wants = match (takes(name, at), wants) {
                    (Takes::Same, wants) => wants,
                    // The condition of an `IF` takes one value wherever the `IF` is.
                    (Takes::One, Takes::Whole) if !matches!(name.as_str(), "IF" | "CHOOSE") => {
                        Takes::Whole
                    }
                    (own, _) => own,
                };
                mark(arg, wants, sheet, names, edits);
            }
        }
        _ => part.children().into_iter().for_each(|child| mark(child, inside, sheet, names, edits)),
    }
}

/// Whether two formulas are the same but for how they are written. Excel writes names and functions its
/// own way when it saves a file.
pub fn is_same(a: &str, b: &str) -> bool {
    a == b
        || match (parse(a), parse(b)) {
            (Ok(a), Ok(b)) => alike(&a, &b),
            _ => false,
        }
}

fn alike(a: &Expr, b: &Expr) -> bool {
    let names = |a: &str, b: &str| a.to_lowercase() == b.to_lowercase();
    let sheets = |a: &Option<Sheets>, b: &Option<Sheets>| match (a, b) {
        (Some(a), Some(b)) => {
            names(&a.first, &b.first)
                && names(a.last.as_deref().unwrap_or(""), b.last.as_deref().unwrap_or(""))
                && a.external == b.external
        }
        (a, b) => a.is_none() && b.is_none(),
    };
    let head = match (truth(a), truth(b)) {
        (Some(a), Some(b)) => return a == b,
        _ => match (&a.kind, &b.kind) {
            (Kind::Area(a), Kind::Area(b)) => {
                sheets(&a.sheets, &b.sheets) && (a.start, a.end) == (b.start, b.end)
            }
            (Kind::Name { sheets: x, name: a }, Kind::Name { sheets: y, name: b }) => {
                sheets(x, y) && names(a, b)
            }
            (Kind::Table(a), Kind::Table(b)) => {
                let text = |own: &TableRef| {
                    let columns = own.columns.as_ref();
                    let columns = columns.map(|(a, b)| (a.to_lowercase(), b.to_lowercase()));
                    (own.table.as_ref().map(|name| name.to_lowercase()), columns)
                };
                text(a) == text(b) && a.rows == b.rows
            }
            (Kind::Call { name: a, .. }, Kind::Call { name: b, .. }) => a == b,
            (Kind::Binary(a, ..), Kind::Binary(b, ..)) => a == b,
            (Kind::Array(a), Kind::Array(b)) => a.iter().map(Vec::len).eq(b.iter().map(Vec::len)),
            (
                Kind::Number(_) | Kind::Text(_) | Kind::Bool(_) | Kind::Error(_) | Kind::Missing,
                _,
            ) => a.kind == b.kind,
            (a, b) => std::mem::discriminant(a) == std::mem::discriminant(b),
        },
    };
    let (a, b) = (a.children(), b.children());
    head && a.len() == b.len() && a.iter().zip(b).all(|(a, b)| alike(a, b))
}

/// `TRUE` and `TRUE()` are one and the same.
fn truth(own: &Expr) -> Option<bool> {
    match &own.kind {
        Kind::Bool(is) => Some(*is),
        Kind::Call { name, args } if args.is_empty() => match name.as_str() {
            "TRUE" => Some(true),
            "FALSE" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names() -> Names {
        let mut names = Names::default();
        names.add("Rate", None, "Inputs!$B$2");
        names.add("Months", None, "Inputs!$B$2:$B$13");
        names.add("Months", Some(1), "Inputs!$B$2");
        names.add_table("Orders");
        names
    }

    fn plain(stored: &str) -> String {
        typed(stored, At { sheet: Some(0), table: None, array: false }, &names())
    }

    fn array(stored: &str) -> String {
        typed(stored, At { sheet: Some(0), table: Some("Orders"), array: true }, &names())
    }

    #[test]
    fn marks_of_the_file_are_taken_out() {
        for (stored, typed) in [
            ("SUM(A1:A3)", "=SUM(A1:A3)"),
            ("_xlfn.LET(_xlpm.x,1,_xlpm.x+1)", "=LET(x,1,x+1)"),
            ("_xlfn._xlws.SORT(A1:A9)", "=SORT(A1:A9)"),
            ("_xlfn.BYROW(A1:C3,_xleta.SUM)", "=BYROW(A1:C3,SUM)"),
            ("\"_xlfn.\"&A1", "=\"_xlfn.\"&A1"),
            ("[0]!Rate*2", "=Rate*2"),
            ("_xlfn.SINGLE(A1:A9)*2", "=@A1:A9*2"),
            ("SUM(_xlfn.ANCHORARRAY(Plan!A1))", "=SUM(Plan!A1#)"),
            ("Orders[[#This Row],[Units]]*2", "=[@Units]*2"),
            ("Orders[[#This Row],[Unit price]]*2", "=[@[Unit price]]*2"),
            ("Other[[#This Row],[Units]:[Price]]", "=Other[@[Units]:[Price]]"),
            ("SUM(Orders[Units])", "=SUM(Orders[Units])"),
            ("A1 +\nB1", "=A1 +\nB1"),
            ("1+", "=1+"),
        ] {
            assert_eq!(array(stored), typed, "{stored}");
        }
    }

    #[test]
    fn one_value_is_marked_where_one_is_wanted() {
        for (stored, typed) in [
            ("A1:A9", "=@A1:A9"),
            ("A1:A9*B1:B9", "=@A1:A9*@B1:B9"),
            ("SUM(A1:A9)", "=SUM(A1:A9)"),
            ("SUM(A1:A9*2)", "=SUM(@A1:A9*2)"),
            ("SUMPRODUCT((A1:A9>2)*LEN(B1:B9))", "=SUMPRODUCT((A1:A9>2)*LEN(B1:B9))"),
            ("SUMPRODUCT(IF(A1:A9>2,B1:B9))", "=SUMPRODUCT(IF(@A1:A9>2,B1:B9))"),
            ("VLOOKUP(A:A,C:D,2,0)", "=VLOOKUP(@A:A,C:D,2,0)"),
            ("SUMIFS(A:A,B:B,C1:C9)", "=SUMIFS(A:A,B:B,@C1:C9)"),
            ("IF(A1,B1:B9,0)", "=IF(A1,@B1:B9,0)"),
            ("SUM(IF(A1,B1:B9,0))", "=SUM(IF(A1,B1:B9,0))"),
            ("Months*Rate", "=@Months*Rate"),
            ("SUM(Months)", "=SUM(Months)"),
            ("Orders[Units]*2", "=@Orders[Units]*2"),
            ("INDEX(A1:A9,3)", "=INDEX(A1:A9,3)"),
            ("INDEX(A1:C9,MATCH(E1,A1:A9,0),2)", "=INDEX(A1:C9,MATCH(E1,A1:A9,0),2)"),
            ("INDEX(A1:C9,E1,2)", "=@INDEX(A1:C9,E1,2)"),
            ("SUM(INDEX(A1:C9,0,2))", "=SUM(INDEX(A1:C9,0,2))"),
            ("OFFSET(A1,1,1)", "=OFFSET(A1,1,1)"),
            ("OFFSET(A1,1,1,3)+1", "=@OFFSET(A1,1,1,3)+1"),
            ("LOOKUP(2,1/(A1:A9<>\"\"),B1:B9)", "=LOOKUP(2,1/(A1:A9<>\"\"),B1:B9)"),
            ("SUM(SUMIF(A:A,{\"x\",\"y\"},B:B))", "=SUM(SUMIF(A:A,{\"x\",\"y\"},B:B))"),
            ("A1*{1,2}", "=@(A1*{1,2})"),
            ("VLOOKUP(A1,B:C,{1,2},0)", "=@VLOOKUP(A1,B:C,{1,2},0)"),
            ("SUM(A1:INDEX(A:A,5))", "=SUM(A1:INDEX(A:A,5))"),
            ("Plan!A1", "=Plan!A1"),
        ] {
            assert_eq!(plain(stored), typed, "{stored}");
        }
        // The name of one sheet comes before that of the workbook.
        let at = At { sheet: Some(1), table: None, array: false };
        assert_eq!(typed("Months*2", at, &names()), "=Months*2");
    }

    #[test]
    fn a_call_gets_one_sign_at_most() {
        assert_eq!(plain("OFFSET(A2,{0,1},0,2)"), "=@OFFSET(A2,{0,1},0,2)");
        assert_eq!(plain("SUM({1,2})*{1,2}"), "=@(SUM({1,2})*{1,2})");
    }

    #[test]
    fn an_array_formula_in_one_cell_stays_in_it() {
        let one = |stored: &str| {
            typed_in_one(stored, At { sheet: Some(0), table: None, array: true }, &names())
        };
        assert_eq!(one("A1:A3*2"), "=@(A1:A3*2)");
        assert_eq!(one("SUM(A1:A3*2)"), "=SUM(A1:A3*2)");
        assert_eq!(one("IF(A1:A3>1,Months)"), "=@(IF(A1:A3>1,Months))");
        assert_eq!(
            one("INDEX(A1:A9,MATCH(1,B1:B9*C1:C9,0))"),
            "=INDEX(A1:A9,MATCH(1,B1:B9*C1:C9,0))"
        );
    }

    #[test]
    fn names_get_plain_letters() {
        let mut names = Names::default();
        assert_eq!(names.plain("Groesse").as_deref(), Some("Groesse"));
        assert_eq!(names.plain("Größe").as_deref(), Some("Groesse_2"));
        assert_eq!(names.plain("Größe").as_deref(), Some("Groesse_2"));
        assert_eq!(names.plain("売上").as_deref(), Some("Name"));
        let at = At { sheet: Some(0), table: None, array: false };
        assert_eq!(
            typed("größe*Plan!Größe+SUM(売上[Bikes])", at, &names),
            "=Groesse_2*Plan!Groesse_2+SUM(Name[Bikes])"
        );
    }

    #[test]
    fn other_workbooks_are_noticed() {
        for text in ["[1]Plan!A1", "SUM('[12]My plan'!A1:B2)", "[2]!Rate", "A1+[1]Plan!A1"] {
            assert!(is_outside(text), "{text}");
        }
        for text in
            ["Orders[1]", "Orders[[#This Row],[1]]", "[0]!Rate", "\"[1]Plan!A1\"", "'a [1]'!A1"]
        {
            assert!(!is_outside(text), "{text}");
        }
    }

    #[test]
    fn a_formula_is_the_same_however_it_is_written() {
        for (a, b) in [
            ("=sum(a1:A3 , 1E-3)", "=SUM(A1:A3,0.001)"),
            ("='Plan'!B2*total", "=Plan!B2*Total"),
            ("=IF(TRUE(),orders[units],\"a\")", "=IF(TRUE,Orders[Units],\"a\")"),
        ] {
            assert!(is_same(a, b), "{a}");
        }
        for (a, b) in [
            ("=A1", "=$A1"),
            ("=A1+B1", "=A1-B1"),
            ("=IF(A1,\"a\")", "=IF(A1,\"A\")"),
            ("=Plan!A1", "=A1"),
            ("=SUM(A1,B1)", "=SUM(A1,B1,C1)"),
            ("=Orders[Units]", "=Orders[Price]"),
            ("=(A1+B1)*2", "=A1+B1*2"),
        ] {
            assert!(!is_same(a, b), "{a}");
        }
    }
}
