//! Reading formulas as text: just enough to tell references from everything else, without a full
//! parser. The calculation engine is what understands them.

use crate::address::{CellPos, CellRange, MAX_COLS, MAX_ROWS, col_name, col_number};
use crate::reference::quoted;

/// The formula as it reads after being copied `rows` down and `cols` to the right, the way Excel
/// moves references: relative parts shift, parts held by `$` stay, and a reference pushed off the
/// sheet becomes `#REF!`.
pub fn shift(formula: &str, rows: i64, cols: i64) -> String {
    if rows == 0 && cols == 0 {
        return formula.to_string();
    }
    each_reference(formula, |_, line, a, b| {
        let (by, most) = match line {
            Line::Row => (rows, MAX_ROWS),
            Line::Col => (cols, MAX_COLS),
        };
        Some((moved(a, by, most)?, moved(b, by, most)?))
    })
}

/// The formula as it reads after the rows of a list on a sheet were sorted, which took it `rows` down.
/// What it reads of the list's rows goes along, as in Excel, and what it reads elsewhere stays, as does
/// a range over all of them.
pub fn carried(formula: &str, rows: i64, sheet: &str, list: (u32, u32)) -> String {
    let own = sheet.to_lowercase();
    each_reference(formula, |sheet, line, a, b| {
        let here = match sheet {
            Before::Nothing => true,
            Before::Sheet(name) => name.to_lowercase() == own,
            Before::Other => false,
        };
        // An end with a `$` stays. With one, a range such as `B$2:B5` runs up to its own row.
        let within = |(held, n): Part| held || (list.0..=list.1).contains(&n);
        let all = !a.0 && !b.0 && a.1 != b.1 && (a.1.min(b.1), a.1.max(b.1)) == list;
        let along = line == Line::Row && here && within(a) && within(b) && !all;
        if !along {
            return Some((a, b));
        }
        Some((moved(a, rows, MAX_ROWS)?, moved(b, rows, MAX_ROWS)?))
    })
}

/// The formula as it reads after rows and columns were put in or taken out, the way Excel follows
/// them. `to` gives the new number of a row or column of the sheet a reference names (none for the
/// formula's own), or nothing when it is gone. A range keeps to what is left of it, and a reference
/// with nothing left is `#REF!`. A reference to several sheets at once, or to another workbook, stays.
pub fn follow(formula: &str, to: impl Fn(Option<&str>, Line, u32) -> Option<u32>) -> String {
    each_reference(formula, |sheet, line, (hold_a, a), (hold_b, b)| {
        let sheet = match sheet {
            Before::Nothing => None,
            Before::Sheet(name) => Some(name),
            Before::Other => return Some(((hold_a, a), (hold_b, b))),
        };
        let most = if line == Line::Row { MAX_ROWS } else { MAX_COLS };
        // The edge of the sheet is where a whole column ends, wherever its cells went.
        let place =
            |n: u32| if n == most { Some(n) } else { to(sheet, line, n).map(|n| n.min(most)) };
        let first = (a.min(b)..=a.max(b)).find_map(place)?;
        let last = (a.min(b)..=a.max(b)).rev().find_map(place)?;
        let (first, last) = (first.min(last), first.max(last));
        Some(if a <= b {
            ((hold_a, first), (hold_b, last))
        } else {
            ((hold_a, last), (hold_b, first))
        })
    })
}

/// The formula as it reads after cells went somewhere else as a block, the way Excel follows a cut and
/// paste. `to` gives the new place of the cells a reference reads, on the sheet it names (none for the
/// formula's own), or nothing when they are gone. Whole columns come with every row, and whole rows
/// with every column. References to several sheets at once or to another workbook stay.
pub fn relocate(
    formula: &str,
    to: impl Fn(Option<&str>, CellRange) -> Option<CellRange>,
) -> String {
    each_whole_reference(formula, |sheet, cols, rows| {
        let sheet = match sheet {
            Before::Nothing => None,
            Before::Sheet(name) => Some(name),
            Before::Other => return Some((cols, rows)),
        };
        let ends = |parts: Ends, most| parts.map_or((1, most), |(a, b)| (a.1, b.1));
        let ((left, right), (top, bottom)) = (ends(cols, MAX_COLS), ends(rows, MAX_ROWS));
        let range =
            to(sheet, CellRange::new(CellPos::new(top, left), CellPos::new(bottom, right)))?;
        let put = |parts: Ends, first, last| {
            parts.map(|((hold_a, a), (hold_b, b))| {
                let (a, b) = if a <= b { (first, last) } else { (last, first) };
                ((hold_a, a), (hold_b, b))
            })
        };
        Some((put(cols, range.start.col, range.end.col), put(rows, range.start.row, range.end.row)))
    })
}

/// The formula as it reads after a list on a sheet got `more` rows at its end. A range over all rows of
/// some of its columns takes them in, as in Excel. One with a `$` at one end only, such as `B$2:B9`, is
/// a running range, and stays. `here` says whether a sheet, or none for the formula's own, is that one.
pub fn grown(
    formula: &str,
    here: impl Fn(Option<&str>) -> bool,
    list: CellRange,
    more: u32,
) -> String {
    each_whole_reference(formula, |sheet, cols, rows| {
        let on_it = match sheet {
            Before::Nothing => here(None),
            Before::Sheet(name) => here(Some(name)),
            Before::Other => false,
        };
        let (Some((left, right)), Some((top, bottom))) = (cols, rows) else {
            return Some((cols, rows));
        };
        let inside = |(_, col): Part| (list.start.col..=list.end.col).contains(&col);
        let all = (top.1, bottom.1) == (list.start.row, list.end.row) && top.1 < bottom.1;
        if !on_it || !all || top.0 != bottom.0 || !inside(left) || !inside(right) {
            return Some((cols, rows));
        }
        Some((cols, Some((top, (bottom.0, bottom.1 + more)))))
    })
}

/// The formula with the sheets it names changed: `to` gives a sheet's name now, or nothing when the
/// sheet is gone, which makes what stood on it `#REF!`. A reference to all sheets from one to another
/// keeps to those that are left, by their `order` before. Names of other workbooks stay.
pub fn rename_sheets(
    formula: &str,
    order: &[String],
    to: impl Fn(&str) -> Option<String>,
) -> String {
    if !formula.contains('!') {
        return formula.to_string();
    }
    let mut out = String::with_capacity(formula.len() + 8);
    let mut rest = formula;
    while let Some(c) = rest.chars().next() {
        let mut len = match c {
            '"' => quoted_len(rest, '"'),
            '\'' => quoted_len(rest, '\''),
            '[' => bracket_len(rest),
            c if is_word(c) => word_len(rest),
            c => c.len_utf8(),
        };
        if is_word(c) && !out.ends_with('!') {
            // Two sheets without quotes, as in `Q1:Q4!B2`. In `Plan!A1:Plan!B2` it is a cell.
            let second = rest[len..]
                .strip_prefix(':')
                .map(word_len)
                .filter(|second| *second > 0 && rest[len + 1 + second..].starts_with('!'));
            len += second.map_or(0, |second| second + 1);
        }
        let (word, after) = rest.split_at(len);
        let named = (c == '\'' || is_word(c)) && after.starts_with('!') && !out.ends_with(']');
        if !named {
            out.push_str(word);
            rest = after;
            continue;
        }
        let name = match word.strip_prefix('\'').and_then(|word| word.strip_suffix('\'')) {
            Some(inner) => inner.replace("''", "'"),
            None => word.to_string(),
        };
        if name.contains(['[', ']']) {
            out.push_str(word);
            rest = after;
            continue;
        }
        let now: Option<Vec<String>> = match name.split_once(':') {
            None => to(&name).map(|name| vec![name]),
            Some((first, last)) => {
                let at = |name: &str| {
                    order.iter().position(|other| other.to_lowercase() == name.to_lowercase())
                };
                // The nearest that is left, on the way to the other end.
                let left = |from: &str, end: &str| {
                    to(from).or_else(|| {
                        let (from, end) = (at(from)?, at(end)?);
                        let between = &order[from.min(end)..=from.max(end)];
                        match from <= end {
                            true => between.iter().find_map(|name| to(name)),
                            false => between.iter().rev().find_map(|name| to(name)),
                        }
                    })
                };
                left(first, last).zip(left(last, first)).map(|(first, last)| vec![first, last])
            }
        };
        match now {
            Some(now) if now.join(":") == name => out.push_str(word),
            Some(now) => {
                let written: Vec<String> = now.iter().map(|name| quoted(name)).collect();
                match written.iter().any(|name| name.starts_with('\'')) && now.len() > 1 {
                    true => out.push_str(&format!("'{}'", now.join(":").replace('\'', "''"))),
                    false => out.push_str(&written.join(":")),
                }
            }
            None => {
                out.push_str("#REF!");
                let read = &after[1..];
                let len = match change_reference(read, Before::Other, &|_, cols, rows| {
                    Some((cols, rows))
                }) {
                    Some((_, len)) => len,
                    None if read.starts_with("#REF!") => "#REF!".len(),
                    None => word_len(read),
                };
                rest = &read[len..];
                continue;
            }
        }
        rest = after;
    }
    out
}

/// A column's name as it stands between the brackets of `Table[Column]`.
pub fn escaped_column(name: &str) -> String {
    name.chars().fold(String::new(), |mut out, c| {
        if matches!(c, '[' | ']' | '#' | '\'' | '@') {
            out.push('\'');
        }
        out.push(c);
        out
    })
}

/// The name that [`escaped_column`] wrote.
pub fn unescaped_column(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        out.extend(if c == '\'' { chars.next().or(Some(c)) } else { Some(c) });
    }
    out
}

/// The formula with a table's columns by their new names, given as the old and the new one. `inside`
/// is for a formula in the table, and changes what has no table name before it, such as `[@Size]`.
pub fn rename_columns(
    formula: &str,
    table: &str,
    inside: bool,
    names: &[(String, String)],
) -> String {
    let names: Vec<(String, String)> =
        names.iter().map(|(old, new)| (old.to_lowercase(), escaped_column(new))).collect();
    let new_name = |name: &str| {
        // More than a name is in there, or `[#Totals]`, or a name of the current row.
        if name.starts_with(['[', '@', '#']) {
            return None;
        }
        let name = unescaped_column(name).to_lowercase();
        names.iter().find(|(old, _)| *old == name).map(|(_, new)| new)
    };
    // One pair of brackets, with what is in it.
    let renamed = |part: &str| -> String {
        let inner = &part[1..part.len() - 1];
        if let Some(new) = new_name(inner) {
            return format!("[{new}]");
        }
        if let Some(new) = inner.strip_prefix('@').and_then(new_name) {
            let plain = new.chars().all(|c| c.is_alphanumeric() || c == '_');
            return if plain { format!("[@{new}]") } else { format!("[@[{new}]]") };
        }
        let mut out = String::from("[");
        let mut rest = inner;
        while let Some(c) = rest.chars().next() {
            let len = match c {
                '[' => bracket_len(rest),
                '\'' => 1 + rest[1..].chars().next().map_or(0, char::len_utf8),
                c => c.len_utf8(),
            };
            let (piece, after) = rest.split_at(len);
            let name = piece.strip_prefix('[').and_then(|piece| piece.strip_suffix(']'));
            match name.and_then(new_name) {
                Some(new) => out.push_str(&format!("[{new}]")),
                None => out.push_str(piece),
            }
            rest = after;
        }
        out.push(']');
        out
    };
    let mut out = String::with_capacity(formula.len() + 8);
    let mut rest = formula;
    // Whether the brackets that come next are of the table.
    let mut ours = inside;
    while let Some(c) = rest.chars().next() {
        let len = match c {
            '"' => quoted_len(rest, '"'),
            '\'' => quoted_len(rest, '\''),
            '[' => bracket_len(rest),
            c if is_word(c) => word_len(rest),
            c => c.len_utf8(),
        };
        let (word, after) = rest.split_at(len);
        match c == '[' && ours && word.ends_with(']') && len > 1 {
            true => out.push_str(&renamed(word)),
            false => out.push_str(word),
        }
        ours = match is_word(c) {
            true => !inside && word.to_lowercase() == table.to_lowercase(),
            false => inside,
        };
        rest = after;
    }
    out
}

/// The formula with a table by its new name.
pub fn rename_table(formula: &str, table: &str, to: &str) -> String {
    each_table(formula, table, false, |spec| format!("{to}{spec}"))
}

/// The formula with a name that belongs to one sheet, read from another as `Plan!Total`, by what `to` has in
/// place of all of it.
pub fn rename_on_sheet(formula: &str, sheet: &str, name: &str, to: &str) -> String {
    let (sheet, name) = (sheet.to_lowercase(), name.to_lowercase());
    let mut out = String::with_capacity(formula.len() + 8);
    let mut rest = formula;
    while let Some(c) = rest.chars().next() {
        let len = match c {
            '"' => quoted_len(rest, '"'),
            '\'' => quoted_len(rest, '\''),
            '[' => bracket_len(rest),
            c if is_word(c) => word_len(rest),
            c => c.len_utf8(),
        };
        let (word, after) = rest.split_at(len);
        let inner = word.strip_prefix('\'').and_then(|word| word.strip_suffix('\''));
        let own = inner.map_or_else(|| word.to_string(), |inner| inner.replace("''", "'"));
        let read = after.strip_prefix('!').filter(|_| own.to_lowercase() == sheet);
        let read = read.map(|read| read.split_at(word_len(read)));
        match read.filter(|(read, _)| read.to_lowercase() == name) {
            Some((_, after)) => {
                out.push_str(to);
                rest = after;
            }
            None => {
                out.push_str(word);
                rest = after;
            }
        }
    }
    out
}

/// The formula with a table's name before the brackets that go without it, as one needs outside the table.
pub fn with_table(formula: &str, table: &str) -> String {
    each_table(formula, table, true, |spec| format!("{table}{spec}"))
}

/// A table as formulas read it: where it is, and what its columns are called.
pub struct TableCells<'a> {
    pub name: &'a str,
    /// The name of its sheet.
    pub sheet: &'a str,
    /// With its headers and its totals.
    pub range: CellRange,
    pub columns: &'a [String],
    pub totals: bool,
}

/// The formula with ranges in place of a table that is one no more. `at` is the cell the formula is in,
/// if it is in one, and `inside` says that it is a cell of the table, which can leave the name out.
pub fn without_table(
    formula: &str,
    table: &TableCells,
    at: Option<CellPos>,
    inside: bool,
) -> String {
    let sheet = quoted(table.sheet);
    each_table(formula, table.name, inside, |spec| match table.cells(spec, at) {
        Ok((range, held)) => {
            let (a, b) = (range.start, range.end);
            let row = if held { "$" } else { "" };
            let first = format!("{sheet}!${}{row}{}", col_name(a.col), a.row);
            match a == b {
                true => first,
                false => format!("{first}:${}{row}{}", col_name(b.col), b.row),
            }
        }
        Err(error) => error.to_string(),
    })
}

impl TableCells<'_> {
    /// The cells that a table's name means with these brackets behind it, or with none, and whether
    /// they are the same ones in every row. Otherwise the error it shows.
    fn cells(&self, spec: &str, at: Option<CellPos>) -> Result<(CellRange, bool), &'static str> {
        const GONE: &str = "#REF!";
        let (top, end) = (self.range.start.row, self.range.end.row);
        let data = (top + 1, end - u32::from(self.totals));
        let this = || {
            // Above and below the table's rows the calculation reads the cell on that row all the same.
            at.map(|at| (at.row, at.row)).ok_or("#VALUE!")
        };
        let column = |name: &str| {
            let name = unescaped_column(name).to_lowercase();
            let at = self.columns.iter().position(|column| column.to_lowercase() == name);
            at.map(|at| self.range.start.col + at as u32).ok_or(GONE)
        };
        let mut rows: Option<(u32, u32)> = None;
        let mut cols: Option<(u32, u32)> = None;
        let mut held = true;
        let mut part = |text: &str| -> Result<(), &'static str> {
            let lines = match text.to_lowercase().as_str() {
                "#all" => (top, end),
                "#data" => data,
                "#headers" => (top, top),
                "#totals" if self.totals => (end, end),
                "#this row" | "@" => {
                    held = false;
                    this()?
                }
                text if text.starts_with('#') => return Err(GONE),
                _ => {
                    let col = column(text)?;
                    let (a, b) = cols.unwrap_or((col, col));
                    cols = Some((a.min(col), b.max(col)));
                    return Ok(());
                }
            };
            let (a, b) = rows.unwrap_or(lines);
            rows = Some((a.min(lines.0), b.max(lines.1)));
            Ok(())
        };
        let mut rest = spec.strip_prefix('[').and_then(|s| s.strip_suffix(']')).unwrap_or("");
        if let Some(after) = rest.strip_prefix('@') {
            part("@")?;
            rest = after;
        }
        if rest.trim_start().starts_with('[') {
            while let Some(c) = rest.chars().next() {
                let len = if c == '[' { bracket_len(rest) } else { c.len_utf8() };
                if let Some(name) = rest[..len].strip_prefix('[') {
                    part(name.strip_suffix(']').unwrap_or(name))?;
                }
                rest = &rest[len..];
            }
        } else if !rest.is_empty() {
            part(rest)?;
        }
        let (top, end) = rows.unwrap_or(data);
        let (left, right) = cols.unwrap_or((self.range.start.col, self.range.end.col));
        Ok((CellRange::new(CellPos::new(top, left), CellPos::new(end, right)), held))
    }
}

/// Writes what a formula says of a table again: `to` is given the brackets behind the name, or nothing.
/// `inside` also takes brackets without a name.
fn each_table(formula: &str, table: &str, inside: bool, to: impl Fn(&str) -> String) -> String {
    let table = table.to_lowercase();
    let mut out = String::with_capacity(formula.len() + 8);
    let mut rest = formula;
    while let Some(c) = rest.chars().next() {
        let len = match c {
            '"' => quoted_len(rest, '"'),
            '\'' => quoted_len(rest, '\''),
            '[' => bracket_len(rest),
            c if is_word(c) => word_len(rest),
            c => c.len_utf8(),
        };
        let (word, after) = rest.split_at(len);
        rest = after;
        // Brackets behind another name are that table's, and those before a `!` or a sheet's name are of
        // another workbook.
        let bare = c == '['
            && inside
            && !out.ends_with(|c| is_word(c) || c == '!')
            && !after.starts_with(|c: char| is_word(c) || c == '!' || c == '\'');
        if bare {
            out.push_str(&to(word));
            continue;
        }
        // A sheet can have the same name, also as the first of several: `Stations:Plan!A1`.
        let of_sheets = after.strip_prefix(':').is_some_and(|after| {
            let len = word_len(after);
            len > 0 && after[len..].starts_with('!')
        });
        let named = is_word(c)
            && !out.ends_with('!')
            && !after.starts_with(['!', '('])
            && !of_sheets
            && word.to_lowercase() == table;
        if !named {
            out.push_str(word);
            continue;
        }
        let spec = if after.starts_with('[') { &after[..bracket_len(after)] } else { "" };
        out.push_str(&to(spec));
        rest = &after[spec.len()..];
    }
    out
}

/// The formula with every reference held by `$`, so it reads the same wherever it is used, as a
/// defined name needs. Nothing when a reference does not say which sheet it is on.
pub fn pinned(formula: &str) -> Option<String> {
    let bare = std::cell::Cell::new(false);
    let out = each_reference(formula, |sheet, _, (_, a), (_, b)| {
        bare.set(bare.get() || matches!(sheet, Before::Nothing));
        Some(((true, a), (true, b)))
    });
    (!bare.get()).then_some(out)
}

/// The formula as it reads the same from any sheet: `sheet` goes before each reference that does not
/// name one. Defined names stay as they are.
pub fn on_sheet(formula: &str, sheet: &str) -> String {
    let before = format!("{}!", quoted(sheet));
    rewritten(formula, &before, |_, cols, rows| Some((cols, rows)))
}

/// Rows or columns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    Row,
    Col,
}

/// What stands before a reference.
#[derive(Clone, Copy)]
enum Before<'a> {
    Nothing,
    /// One sheet of this workbook.
    Sheet(&'a str),
    /// Several sheets, or a sheet of another workbook.
    Other,
}

/// Writes a formula again with every reference changed. `change` gets both ends of a reference, the
/// same one twice for a single cell, once for its rows and once for its columns; nothing makes the
/// reference an error.
fn each_reference(
    formula: &str,
    change: impl Fn(Before, Line, Part, Part) -> Option<(Part, Part)>,
) -> String {
    each_whole_reference(formula, |before, cols, rows| {
        let line = |line, parts: Ends| match parts {
            Some((a, b)) => change(before, line, a, b).map(Some),
            None => Some(None),
        };
        Some((line(Line::Col, cols)?, line(Line::Row, rows)?))
    })
}

/// As [`each_reference`], with the columns and the rows of a reference at once. Whole columns have no
/// rows, and whole rows no columns.
fn each_whole_reference(
    formula: &str,
    change: impl Fn(Before, Ends, Ends) -> Option<(Ends, Ends)>,
) -> String {
    rewritten(formula, "", change)
}

/// As [`each_whole_reference`], with `sheet` put before the references that have no sheet.
fn rewritten(
    formula: &str,
    sheet: &str,
    change: impl Fn(Before, Ends, Ends) -> Option<(Ends, Ends)>,
) -> String {
    let mut out = String::with_capacity(formula.len() + 8);
    let mut rest = formula;
    // The sheet's name or other word that was read last, and what stood right before it.
    let mut word = "";
    let mut before_word = None;
    // Whether that word is a name, and whether a colon joins it to a name before it.
    let (mut named, mut joined) = (false, false);
    while let Some(c) = rest.chars().next() {
        let len = match c {
            '"' => quoted_len(rest, '"'),
            '\'' => quoted_len(rest, '\''),
            '[' => bracket_len(rest),
            // The dot of a trimmed range whose start is not a cell, as in `INDEX(A:A,3):.E10`.
            '.' if out.trim_end().ends_with(':') => 1,
            c if is_word(c) => {
                let name = word.strip_prefix('\'').and_then(|w| w.strip_suffix('\''));
                let name = name.map(|name| name.replace("''", "'"));
                let name = name.as_deref().unwrap_or(word);
                let before = match out.ends_with('!') {
                    false => Before::Nothing,
                    true if joined || before_word == Some(']') => Before::Other,
                    true if name.contains([':', '[']) => Before::Other,
                    true => Before::Sheet(name),
                };
                if let Some((moved, len)) = change_reference(rest, before, &change) {
                    before_word = out.chars().last();
                    word = &rest[..len];
                    (named, joined) = (false, false);
                    // What ends in `!` is two sheets, and the reference on them follows.
                    if matches!(before, Before::Nothing) && !moved.ends_with('!') {
                        out.push_str(sheet);
                    }
                    out.push_str(&moved);
                    rest = &rest[len..];
                    continue;
                }
                word_len(rest)
            }
            c => c.len_utf8(),
        };
        if c != '!' {
            before_word = out.chars().last();
            word = &rest[..len];
            joined = named && (c == ':' || before_word == Some(':'));
            named = joined || c == '\'' || is_word(c);
        }
        out.push_str(&rest[..len]);
        rest = &rest[len..];
    }
    out
}

/// Something a formula names.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Mention {
    /// A sheet of this workbook, as it is called.
    Sheet(String),
    /// A word that is called: a function, or a name that stands for one.
    Call(String),
    /// Any other word, such as a defined name, a table or a cell.
    Word(String),
}

/// What a formula or a reference names. Of a reference to several sheets, the first and the last.
pub fn mentions(formula: &str) -> Vec<Mention> {
    let mut out = Vec::new();
    let mut rest = formula;
    // What stood right before, and whether that was a colon after a word.
    let (mut before, mut joined) = (None, false);
    // Whether that was a word with no sheet before it.
    let mut bare = false;
    while let Some(c) = rest.chars().next() {
        let len = match c {
            c if is_word(c) => word_len(rest),
            '#' => error_len(rest),
            c => enclosed_len(rest).unwrap_or(c.len_utf8()),
        };
        let (text, after) = rest.split_at(len);
        let is_sheet = after.starts_with('!') && before != Some(']');
        if c == '\'' && is_sheet {
            let name = text.trim_matches('\'').replace("''", "'");
            if !name.contains('[') {
                out.extend(name.split(':').map(|name| Mention::Sheet(name.to_string())));
            }
        } else if is_word(c) && is_sheet {
            if joined && let Some(Mention::Word(first)) = out.pop() {
                out.push(Mention::Sheet(first));
            }
            out.push(Mention::Sheet(text.to_string()));
        } else if is_word(c) && after.trim_start().starts_with('(') {
            out.push(Mention::Call(text.to_string()));
        } else if is_word(c) {
            out.push(Mention::Word(text.to_string()));
        }
        joined = c == ':' && bare;
        bare = is_word(c) && before != Some('!');
        before = text.chars().last();
        rest = after;
    }
    out
}

/// The length of an error value such as `#DIV/0!`, or one for the `#` after a cell.
fn error_len(text: &str) -> usize {
    let inner = |c: char| c.is_ascii_alphanumeric() || matches!(c, '/' | '_');
    let end = text[1..].find(|c| !inner(c)).map_or(text.len(), |end| end + 1);
    let is_error = end > 1 && text[end..].starts_with(['!', '?']);
    if is_error { end + 1 } else { 1 }
}

/// The parts of a formula or a line that spaces and references cannot appear in: text, quoted sheet
/// names and square brackets. Gives the length of the one that starts here, or none.
pub fn enclosed_len(text: &str) -> Option<usize> {
    match text.chars().next()? {
        q @ ('"' | '\'') => Some(quoted_len(text, q)),
        '[' => Some(bracket_len(text)),
        _ => None,
    }
}

/// The length of a quoted part, where a doubled quote stands for one. Runs to the end when it is
/// never closed.
fn quoted_len(text: &str, quote: char) -> usize {
    let mut chars = text.char_indices().skip(1).peekable();
    while let Some((i, c)) = chars.next() {
        if c == quote && chars.next_if(|&(_, next)| next == quote).is_none() {
            return i + c.len_utf8();
        }
    }
    text.len()
}

/// The length of a bracketed part, such as `[[#Headers],[Rides per day]]`. Inside one, `'` escapes
/// the next character.
fn bracket_len(text: &str) -> usize {
    let mut depth = 0;
    let mut chars = text.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '\'' => {
                chars.next();
            }
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    return i + 1;
                }
            }
            _ => {}
        }
    }
    text.len()
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '.' | '\\' | '?' | '$')
}

fn word_len(text: &str) -> usize {
    text.find(|c| !is_word(c)).unwrap_or(text.len())
}

/// One row or column of a reference: whether `$` holds it, and its number.
type Part = (bool, u32);
/// The first and last row or column of a reference, when it names any.
type Ends = Option<(Part, Part)>;

fn col_part(text: &str) -> Option<Part> {
    let letters = text.strip_prefix('$').unwrap_or(text);
    Some((letters.len() < text.len(), col_number(&letters.to_ascii_uppercase())?))
}

fn row_part(text: &str) -> Option<Part> {
    let digits = text.strip_prefix('$').unwrap_or(text);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let row = digits.parse().ok().filter(|r| (1..=MAX_ROWS).contains(r))?;
    Some((digits.len() < text.len(), row))
}

fn moved((held, n): Part, by: i64, max: u32) -> Option<Part> {
    let to = if held { i64::from(n) } else { i64::from(n) + by };
    u32::try_from(to).ok().filter(|n| (1..=max).contains(n)).map(|n| (held, n))
}

fn dollar(held: bool) -> &'static str {
    if held { "$" } else { "" }
}

fn col_text((held, n): Part) -> String {
    format!("{}{}", dollar(held), col_name(n))
}

fn row_text((held, n): Part) -> String {
    format!("{}{n}", dollar(held))
}

/// One end of a reference: a cell, or a whole column or row.
enum End {
    Cell(Part, Part),
    Col(Part),
    Row(Part),
}

/// The word at the start of a text as the end of a reference, with its length. A function or a
/// sheet's name is not one, whatever it looks like.
fn end(text: &str) -> Option<(End, usize)> {
    let mut len = word_len(text);
    // The dot of a trimmed range, `A1.:.E10`, belongs to its colon.
    if text[..len].ends_with('.') && text[len..].starts_with(':') {
        len -= 1;
    }
    let (word, after) = text.split_at(len);
    // Excel lets a space stand before a function's bracket. After a cell, that would be a cell
    // meeting a range, so only the function whose name is also a cell counts.
    let function = word.eq_ignore_ascii_case("LOG10") && after.trim_start().starts_with('(');
    if function || after.starts_with(['(', '!']) {
        return None;
    }
    if let Some(col) = col_part(word) {
        return Some((End::Col(col), len));
    }
    if let Some(row) = row_part(word) {
        return Some((End::Row(row), len));
    }
    // The row starts at the first digit, or at the `$` before it.
    let digit = word.find(|c: char| c.is_ascii_digit())?;
    let split = if word[..digit].ends_with('$') { digit - 1 } else { digit };
    Some((End::Cell(col_part(&word[..split])?, row_part(&word[split..])?), len))
}

/// The cell, range, whole columns or whole rows at the start of a text, changed, with the length of
/// what it replaces. When any part is gone, the whole reference is an error.
fn change_reference(
    text: &str,
    before: Before,
    change: &impl Fn(Before, Ends, Ends) -> Option<(Ends, Ends)>,
) -> Option<(String, usize)> {
    let (first, first_len) = end(text)?;
    let after = &text[first_len..];
    // Excel lets spaces stand around the colon, and a dot on either side trims the range.
    let colon = after.trim_start();
    let colon = colon.strip_prefix('.').unwrap_or(colon).strip_prefix(':').map(str::trim_start);
    let colon = colon.map(|rest| rest.strip_prefix('.').unwrap_or(rest));
    if matches!(before, Before::Nothing)
        && let Some(rest) = colon
        && let len = word_len(rest)
        && len > 0
        && rest[len..].starts_with('!')
    {
        // Two sheets, as in `Q1:Q4!B2`, which reads B2 on every sheet between them.
        let len = text.len() - rest.len() + len + 1;
        return Some((text[..len].to_string(), len));
    }
    let second = colon.and_then(|rest| {
        let (second, len) = end(rest)?;
        let start = text.len() - rest.len();
        Some((second, start, start + len))
    });
    let row = |a, b| change(before, None, Some((a, b)))?.1;
    let col = |a, b| change(before, Some((a, b)), None)?.0;
    let both = |c, c2, r, r2| {
        let (cols, rows) = change(before, Some((c, c2)), Some((r, r2)))?;
        cols.zip(rows)
    };
    let cell = |c, r| col_text(c) + &row_text(r);
    let (ends, between, len) = match (first, second) {
        (End::Cell(c, r), Some((End::Cell(c2, r2), start, len))) => {
            let ends = both(c, c2, r, r2);
            (ends.map(|((c, c2), (r, r2))| (cell(c, r), cell(c2, r2))), first_len..start, len)
        }
        (End::Col(a), Some((End::Col(b), start, len))) => {
            (col(a, b).map(|(a, b)| (col_text(a), col_text(b))), first_len..start, len)
        }
        (End::Row(a), Some((End::Row(b), start, len))) => {
            (row(a, b).map(|(a, b)| (row_text(a), row_text(b))), first_len..start, len)
        }
        (End::Cell(c, r), _) => {
            let ends = both(c, c, r, r);
            (ends.map(|((c, _), (r, _))| (cell(c, r), String::new())), 0..0, first_len)
        }
        // A lone word such as `B` is a name, and a lone number a number.
        _ => return None,
    };
    let changed = ends.map(|(a, b)| a + &text[between] + &b);
    Some((changed.unwrap_or_else(|| "#REF!".into()), len))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_read_from_another_sheet() {
        let to = |formula: &str| rename_on_sheet(formula, "My plan", "Total", "Rate");
        assert_eq!(to("='my plan'!total*2"), "=Rate*2");
        assert_eq!(to("='My plan'!Totals+Total+Plan!Total"), "='My plan'!Totals+Total+Plan!Total");
        assert_eq!(
            rename_on_sheet("=Plan!Total&\"Plan!Total\"", "plan", "TOTAL", "X"),
            "=X&\"Plan!Total\""
        );
    }

    #[test]
    fn a_formula_says_which_sheets_and_names_it_uses() {
        let sheets = |formula: &str| -> Vec<String> {
            let sheet = |mention| match mention {
                Mention::Sheet(name) => Some(name),
                _ => None,
            };
            mentions(formula).into_iter().filter_map(sheet).collect()
        };
        assert_eq!(sheets("='Ann''s plan'!A1+Costs!B2:B4"), ["Ann's plan", "Costs"]);
        assert_eq!(sheets("=SUM(Jan:Mar!A1,'Q1:Q 3'!B2)"), ["Jan", "Mar", "Q1", "Q 3"]);
        assert_eq!(sheets("=\"Costs!A1\"&[1]Costs!A1&'[b.xlsx]Costs'!A1"), Vec::<String>::new());
        assert_eq!(sheets("=SUM(Costs!A1:Costs!B2)"), ["Costs", "Costs"]);
        assert_eq!(mentions("=NOW ()"), [Mention::Call("NOW".into())]);
        let words = mentions("=Rate*Trips[Costs]");
        assert_eq!(words, ["Rate", "Trips"].map(|w| Mention::Word(w.into())));
        assert_eq!(mentions("=YEAR(2)"), [Mention::Call("YEAR".into()), Mention::Word("2".into())]);
        assert_eq!(sheets("=IF(A1#,#DIV/0!,#REF!)+#VALUE!+Costs!A1"), ["Costs"]);
    }

    #[test]
    fn references_move_like_a_copy_in_excel() {
        for (from, to) in [
            ("=B4*(1+Inputs!$C$12)", "=C6*(1+Inputs!$C$12)"),
            ("=SUM(B$5:$B6)", "=SUM(C$5:$B8)"),
            ("=b4", "=C6"),
            ("='Q1 costs'!A1+'It''s A1'!B2", "='Q1 costs'!B3+'It''s A1'!C4"),
            ("=SUM(B:D)+SUM($A:A)+SUM(2:$3)", "=SUM(C:E)+SUM($A:B)+SUM(4:$3)"),
            ("=A1#", "=B3#"),
            ("=SUM(A : B)+SUM(A1 :B2)+LOG10 (A1)", "=SUM(B : C)+SUM(B3 :C4)+LOG10 (B3)"),
            ("=A1:INDEX(B:B,3)", "=B3:INDEX(C:C,3)"),
            ("=A1 B1:B2", "=B3 C3:C4"),
            ("=SUM(Q1:Q4!B2)", "=SUM(Q1:Q4!C4)"),
            ("=SUM(Inputs!A1:Inputs!B5)", "=SUM(Inputs!B3:Inputs!C7)"),
            ("=SUM(INDEX(A:A,3):.E10)", "=SUM(INDEX(B:B,3):.F12)"),
            ("=SUM(A1:.E10)+SUM(A1.:.E10)+SUM(A.:.B)", "=SUM(B3:.F12)+SUM(B3.:.F12)+SUM(B.:.C)"),
            ("=Inputs!B7&\"A1 \"\"B2\"\"\"&B2", "=Inputs!C9&\"A1 \"\"B2\"\"\"&C4"),
        ] {
            assert_eq!(shift(from, 2, 1), to, "{from}");
        }
    }

    #[test]
    fn everything_else_stays() {
        for formula in [
            "=BikesStart+Tax_A1+Rate.B2",
            "=LOG10(100)+ATAN2(1,2)",
            "=Q1!$A$1",
            "=Stations[Rides A1]+Stations[[#Totals],[B2]]+T['[A1]",
            "=1E5+1.5E-3+TRUE",
            "=IF(FinalMargin>0.3,\"On A1\",\"never closed A1",
            "=[Book.xlsx]Sheet!$A$1",
            "=Größe1+#REF!+#N/A",
        ] {
            assert_eq!(shift(formula, 3, 3), formula);
        }
    }

    #[test]
    fn a_reference_pushed_off_the_sheet_is_an_error() {
        assert_eq!(shift("=A1+XFD1", 0, 1), "=B1+#REF!");
        assert_eq!(shift("=A2+A1", -1, 0), "=A1+#REF!");
        assert_eq!(shift("=SUM(A:XFD)", 0, 1), "=SUM(#REF!)");
        assert_eq!(shift("=SUM(A1:B2)+SUM(1:2)", -1, 0), "=SUM(#REF!)+SUM(#REF!)");
        assert_eq!(shift("=$XFD$1048576", 5, 5), "=$XFD$1048576");
    }

    #[test]
    fn references_follow_the_rows_they_point_at() {
        // Row 3 of every sheet is gone, and two rows were put in above row 6 of Plan.
        let to = |sheet: Option<&str>, line, n: u32| match (sheet, line) {
            (_, Line::Row) if n == 3 => None,
            (None | Some("Plan" | "It's"), Line::Row) if n >= 6 => Some(n + 1),
            (_, Line::Row) if n > 3 => Some(n - 1),
            _ => Some(n),
        };
        for (from, followed) in [
            ("=A2+A3+$A$4", "=A2+#REF!+$A$3"),
            ("=SUM(A3:A9)+SUM(A1:A3)+SUM(3:3)", "=SUM(A3:A10)+SUM(A1:A2)+SUM(#REF!)"),
            ("=SUM(B:B)+SUM(A3:A1048576)", "=SUM(B:B)+SUM(A3:A1048576)"),
            ("=Costs!A7+Plan!A7+'It''s'!A7+Costs!A3", "=Costs!A6+Plan!A8+'It''s'!A8+Costs!#REF!"),
            ("=SUM(Q1:Q4!A7)+[1]Plan!A7+SUM(A9:A6)", "=SUM(Q1:Q4!A7)+[1]Plan!A7+SUM(A10:A7)"),
            ("=\"A7\"&Rate7x&A7#", "=\"A7\"&Rate7x&A8#"),
            ("=SUM(Costs:Plan!A7)+'Costs:Plan'!A7", "=SUM(Costs:Plan!A7)+'Costs:Plan'!A7"),
            ("=SUM(Plan!A6:Plan!A7)+(Rate):Plan!A7", "=SUM(Plan!A7:Plan!A8)+(Rate):Plan!A8"),
            ("=IF(Rate,Plan!A7)", "=IF(Rate,Plan!A8)"),
        ] {
            assert_eq!(follow(from, to), followed, "{from}");
        }
    }

    #[test]
    fn references_follow_cells_that_were_cut_and_pasted() {
        // B2:C5 of Plan went to E10.
        let from: CellRange = "B2:C5".parse().unwrap();
        let to = |sheet: Option<&str>, at: CellRange| {
            let here = sheet.is_none_or(|sheet| sheet == "Plan");
            if !here || !(from.contains(at.start) && from.contains(at.end)) {
                return (at.start != CellPos::new(9, 9)).then_some(at);
            }
            let place = |pos: CellPos| CellPos::new(pos.row + 8, pos.col + 3);
            Some(CellRange::new(place(at.start), place(at.end)))
        };
        for (before, after) in [
            ("=B2+$C$5+D2", "=E10+$F$13+D2"),
            ("=SUM(C4:B3)+SUM(B2:B9)+SUM(B:B)", "=SUM(F12:E11)+SUM(B2:B9)+SUM(B:B)"),
            ("=Plan!B2+Costs!B2+'Plan'!C$3", "=Plan!E10+Costs!B2+'Plan'!F$11"),
            ("=I9+B2#", "=#REF!+E10#"),
            ("=SUM(Q1:Q4!B2)&\"B2\"", "=SUM(Q1:Q4!B2)&\"B2\""),
        ] {
            assert_eq!(relocate(before, to), after, "{before}");
        }
    }

    #[test]
    fn formulas_follow_a_sheet_s_name() {
        let to = |name: &str| match name {
            "Plan" | "plan" => Some("Year 1".to_string()),
            "It's" => Some("Its".to_string()),
            "Gone" => None,
            other => Some(other.to_string()),
        };
        for (before, after) in [
            ("=Plan!B2+plan!$C:$C", "='Year 1'!B2+'Year 1'!$C:$C"),
            ("=SUM(Plan!A1:Plan!B2)", "=SUM('Year 1'!A1:'Year 1'!B2)"),
            ("='It''s'!A1+Costs!A1+Plan", "=Its!A1+Costs!A1+Plan"),
            ("=SUM(Q1:Plan!B2)+SUM('Q1:It''s'!B2)", "=SUM('Q1:Year 1'!B2)+SUM('Q1:Its'!B2)"),
            ("=\"Plan!B2\"&T[Plan!x]&[1]Plan!B2", "=\"Plan!B2\"&T[Plan!x]&[1]Plan!B2"),
            ("='[a.xlsx]Plan'!B2+Plan!Total", "='[a.xlsx]Plan'!B2+'Year 1'!Total"),
            ("=SUM(Gone!B2:C4)*2+Gone!Total-Gone!#REF!", "=SUM(#REF!)*2+#REF!-#REF!"),
        ] {
            assert_eq!(rename_sheets(before, &[], to), after, "{before}");
        }
        let order = ["Q1", "Q2", "Q3", "Q4"].map(String::from);
        for (gone, after) in [
            (&["Q4"][..], "=SUM('Q1:Q3'!B2)"),
            (&["Q1", "Q2"], "=SUM('Q3:Q4'!B2)"),
            (&["Q2"], "=SUM(Q1:Q4!B2)"),
            (&["Q1", "Q2", "Q3", "Q4"], "=SUM(#REF!)"),
        ] {
            let to = |name: &str| (!gone.contains(&name)).then(|| name.to_string());
            assert_eq!(rename_sheets("=SUM(Q1:Q4!B2)", &order, to), after, "{gone:?}");
        }
    }

    #[test]
    fn formulas_follow_a_column_s_name() {
        let to = |new: &str| [("Size".to_string(), new.to_string())];
        for (before, after) in [
            ("=SUM(Things[Size])+things[size]", "=SUM(Things[Net weight])+things[Net weight]"),
            ("=Things[@Size]*2", "=Things[@[Net weight]]*2"),
            ("=Things[@[Size]]", "=Things[@[Net weight]]"),
            ("=SUM(Things[[#All],[Cost]:[Size]])", "=SUM(Things[[#All],[Cost]:[Net weight]])"),
            (
                "=Other[Size]&\"Things[Size]\"&Things[Sizes]",
                "=Other[Size]&\"Things[Size]\"&Things[Sizes]",
            ),
            ("=[@Size]", "=[@Size]"),
        ] {
            assert_eq!(rename_columns(before, "Things", false, &to("Net weight")), after);
        }
        let inside = rename_columns("=[@Size]+[Size]+A[Size]", "Things", true, &to("Kg [net]"));
        assert_eq!(inside, "=[@[Kg '[net']]]+[Kg '[net']]+A[Size]");
        let swap = [("A", "B"), ("B", "A")].map(|(old, new)| (old.to_string(), new.to_string()));
        assert_eq!(rename_columns("=T[A]-T[[B]:[C]]", "T", false, &swap), "=T[B]-T[[A]:[C]]");
        let at = [("a@b".to_string(), "@c".to_string())];
        assert_eq!(rename_columns("=T[a'@b]+T[a@b]", "T", false, &at), "=T['@c]+T['@c]");
    }

    #[test]
    fn a_name_s_formula_is_held_in_place() {
        let held = "=1+Inputs!$B$2*SUM('A b'!$C:$D)+Q1:Q4!$B$2+Rate";
        assert_eq!(pinned("=1+Inputs!B2*SUM('A b'!C:$D)+Q1:Q4!B$2+Rate").as_deref(), Some(held));
        assert_eq!(pinned("=Inputs!B2+B3"), None);
    }

    #[test]
    fn a_formula_goes_along_when_its_row_is_sorted() {
        let cases = [
            ("=B5*C5", "=B2*C2"),
            ("=B5/B$9+Plan!B5+'PLAN'!B4", "=B2/B$9+Plan!B2+'PLAN'!B1"),
            ("=B5*Rates!B5*B20", "=B2*Rates!B5*B20"),
            ("=B5/SUM(B2:B9)+SUM(B4:B5)", "=B2/SUM(B2:B9)+SUM(B1:B2)"),
            ("=SUM(B$2:B9)+SUM(B$1:B9)", "=SUM(B$2:B6)+SUM(B$1:B6)"),
        ];
        for (before, after) in cases {
            assert_eq!(carried(before, -3, "Plan", (2, 9)), after, "{before}");
        }
    }

    #[test]
    fn what_reads_a_whole_list_reads_its_new_rows() {
        let list = "B2:C5".parse().unwrap();
        let cases = [
            ("=SUM(B2:B5)/B5", "=SUM(B2:B7)/B5"),
            ("=SUM(B$2:B$5)+SUM(B$2:B5)", "=SUM(B$2:B$7)+SUM(B$2:B5)"),
            ("=SUM(Plan!B2:C5,Rates!B2:C5,A2:B5)", "=SUM(Plan!B2:C7,Rates!B2:C5,A2:B5)"),
        ];
        for (before, after) in cases {
            let here = |sheet: Option<&str>| sheet.is_none_or(|sheet| sheet == "Plan");
            assert_eq!(grown(before, here, list, 2), after, "{before}");
        }
    }

    #[test]
    fn a_table_gets_another_name() {
        let cases = [
            ("=SUM(Things[Size])+ROWS(things)", "=SUM(Parts[Size])+ROWS(Parts)"),
            ("=Things!A1+Things:Plan!B2+'Things'!C3", "=Things!A1+Things:Plan!B2+'Things'!C3"),
            ("=\"Things\"&Things[[#Totals],[A]]&Thing", "=\"Things\"&Parts[[#Totals],[A]]&Thing"),
            ("=Other[Things]", "=Other[Things]"),
        ];
        for (before, after) in cases {
            assert_eq!(rename_table(before, "Things", "Parts"), after);
        }
        let bare = "=[@Size]*Other[Size]+SUM([Size])";
        assert_eq!(with_table(bare, "T"), "=T[@Size]*Other[Size]+SUM(T[Size])");
    }

    #[test]
    fn ranges_take_the_place_of_a_table() {
        let columns = ["Size".to_string(), "Net [kg]".to_string(), "Left".to_string()];
        let range = "B2:D6".parse().unwrap();
        let table =
            TableCells { name: "Things", sheet: "My plan", range, columns: &columns, totals: true };
        let at = Some(CellPos::new(4, 4));
        let cases = [
            ("=SUM(Things[Size])", "=SUM('My plan'!$B$3:$B$5)"),
            ("=ROWS(Things)", "=ROWS('My plan'!$B$3:$D$5)"),
            ("=Things[#All]", "='My plan'!$B$2:$D$6"),
            ("=Things[[#Totals],[Net '[kg']]]", "='My plan'!$C$6"),
            ("=[@Size]*[@[Net '[kg']]]", "='My plan'!$B4*'My plan'!$C4"),
            ("=SUM(Things[@[Size]:[Left]])", "=SUM('My plan'!$B4:$D4)"),
            ("=Things[[#Headers], [#Data], [Size]:[Left]]", "='My plan'!$B$2:$D$5"),
            ("=Things[Gone]+Other[Size]+[1]Plan!A1", "=#REF!+Other[Size]+[1]Plan!A1"),
        ];
        for (before, after) in cases {
            assert_eq!(without_table(before, &table, at, true), after, "{before}");
        }
        assert_eq!(without_table("=[@Size]", &table, at, false), "=[@Size]");
        assert_eq!(without_table("=Things[@Size]", &table, None, false), "=#VALUE!");
    }
}
