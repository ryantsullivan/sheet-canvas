//! Turns the formula text a person types into the text an Excel file stores.
//!
//! | Typed               | Stored                                        |
//! | ------------------- | --------------------------------------------- |
//! | `[@Units]`          | `Orders[[#This Row],[Units]]`                 |
//! | `[Units]`           | `Orders[Units]`                               |
//! | `@A1:A9`            | `SINGLE(A1:A9)`, one value from a range       |
//! | `A1#`               | `ANCHORARRAY(A1)`, the cells `A1` spills into |
//! | `LET(x,1,x+1)`      | `LET(_xlpm.x,1,_xlpm.x+1)`                    |
//!
//! The newer functions' `_xlfn.` prefixes are added by the writer below us.

use std::ops::Range;

use sheet_model::CellPos;

use crate::book::Table;
use sheet_model::functions::is_function;

/// Excel's limit on the length of a formula.
const LONGEST: usize = 8192;

/// Excel's limit on a text inside a formula. A longer one makes it repair the file.
const LONGEST_TEXT: usize = 255;

/// The number of Excel's last column, `XFD`.
const LAST_COLUMN: u32 = 16_384;

const ERRORS: [&str; 14] = [
    "#NULL!",
    "#DIV/0!",
    "#VALUE!",
    "#REF!",
    "#NAME?",
    "#NUM!",
    "#N/A",
    "#GETTING_DATA",
    "#SPILL!",
    "#CALC!",
    "#FIELD!",
    "#BLOCKED!",
    "#CONNECT!",
    "#BUSY!",
];

#[derive(Debug, PartialEq, Eq)]
pub enum Unwritable {
    TooLong,
    /// A text inside the formula is longer than Excel takes.
    LongText,
    /// `[@Column]` or `[Column]` outside any table.
    NoTable,
    /// `@` with nothing after it to take a value from.
    LoneAt,
    /// `#` that is neither an error value nor after a cell that spills.
    LoneSpill,
    /// `LAMBDA(x,[y],…)`: how Excel stores an optional parameter is not something we write yet.
    Optional,
}

/// A name a formula gives to one of its own values.
struct Variable {
    /// Lowercase.
    name: String,
    /// Whether the value is known to be a function.
    function: bool,
    /// Where the name is given.
    at: usize,
    /// The place of the bracket that opens the `LET` or `LAMBDA` it belongs to.
    bracket: usize,
    /// Where the name can be used: up to the closing bracket, and with `LET` only after its value.
    scope: Range<usize>,
}

/// What a formula says about its own words.
#[derive(Default)]
struct Words {
    variables: Vec<Variable>,
    /// Where one of Excel's functions is handed to another by its name alone, as in
    /// `BYROW(A1:C3,SUM)`.
    passed: Vec<usize>,
}

/// The stored form of `text`, without its `=`, in a cell at `at` on a sheet holding `tables`.
pub fn stored(text: &str, at: CellPos, tables: &[Table]) -> Result<String, Unwritable> {
    // Excel breaks a line with one character.
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let text = text.strip_prefix('=').unwrap_or(&text);
    let table = tables.iter().find(|t| t.range.contains(at));
    let out = convert(text, 0, table, &words(text)?)?;
    if out.encode_utf16().count() > LONGEST {
        return Err(Unwritable::TooLong);
    }
    Ok(out)
}

/// Converts a part of a formula that starts at `offset` in the whole.
fn convert(
    text: &str,
    offset: usize,
    table: Option<&Table>,
    words: &Words,
) -> Result<String, Unwritable> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    // Where the reference being read starts in `out`, and the same for each open bracket.
    let (mut reference, mut open): (Option<usize>, Vec<usize>) = (None, Vec::new());
    let mut spaced = false;
    while let Some(c) = rest.chars().next() {
        let at = offset + text.len() - rest.len();
        let from = out.len();
        let taken = match c {
            '"' | '\'' => {
                let end = quoted(rest);
                if c == '"' && is_long(&rest[..end]) {
                    return Err(Unwritable::LongText);
                }
                out.push_str(&rest[..end]);
                end
            }
            // An array constant holds no references.
            '{' => {
                let end = braces(rest);
                let mut inside = &rest[..end];
                while let Some(start) = inside.find('"') {
                    let text = &inside[start..][..quoted(&inside[start..])];
                    if is_long(text) {
                        return Err(Unwritable::LongText);
                    }
                    inside = &inside[start + text.len()..];
                }
                out.push_str(&rest[..end]);
                end
            }
            '[' => {
                let Some(end) = closing(rest) else {
                    out.push_str(rest);
                    break;
                };
                let inside = &rest[1..end - 1];
                // A bracket before a word names another workbook: `[Plan.xlsx]Costs!A1`.
                let outside = rest[end..].starts_with(is_word);
                if !out.ends_with(is_word) && !outside {
                    out.push_str(&table.ok_or(Unwritable::NoTable)?.name);
                }
                match inside.trim_start().strip_prefix('@').map(str::trim) {
                    None => out.push_str(&rest[..end]),
                    Some("") => out.push_str("[#This Row]"),
                    Some(c) if c.starts_with('[') => {
                        out.push_str(&format!("[[#This Row],{c}]"));
                    }
                    Some(c) => out.push_str(&format!("[[#This Row],[{c}]]")),
                }
                end
            }
            '@' => {
                let from = rest.len() - rest[1..].trim_start().len();
                let end = from + operand(&rest[from..]);
                if end == from {
                    return Err(Unwritable::LoneAt);
                }
                let inside = convert(&rest[from..end], at + from, table, words)?;
                out.push_str(&format!("SINGLE({inside})"));
                end
            }
            '#' => {
                let error = ERRORS.iter().find(|error| {
                    rest.get(..error.len()).is_some_and(|text| text.eq_ignore_ascii_case(error))
                });
                match (reference, error) {
                    // An error value, such as `#N/A`, whose letters are not names.
                    (None, Some(error)) => {
                        out.push_str(error);
                        error.len()
                    }
                    (Some(_), Some(error)) if out.ends_with('!') => {
                        out.push_str(error);
                        error.len()
                    }
                    (Some(start), _) => {
                        out.truncate(out.trim_end().len());
                        out.insert_str(start, "ANCHORARRAY(");
                        out.push(')');
                        1
                    }
                    (None, None) => return Err(Unwritable::LoneSpill),
                }
            }
            c if is_word(c) => {
                let end = rest.find(|c| !is_word(c)).unwrap_or(rest.len());
                let word = &rest[..end];
                let called = rest[end..].starts_with('(');
                let upper = word.to_uppercase();
                let lower = word.to_lowercase();
                // `Orders[` is a table, whatever the formula calls its own values.
                let table = rest[end..].starts_with('[');
                let own = !table
                    && words.variables.iter().any(|own| {
                        own.name == lower
                            && (own.at == at || own.scope.contains(&at))
                            && (!called || own.function || !is_function(&upper))
                    });
                let column =
                    is_column(word) && (starts_with_column(&rest[end..]) || ends_with_column(&out));
                if own && !column && !out.ends_with('\'') {
                    out.push_str("_xlpm.");
                    out.push_str(word);
                } else if words.passed.contains(&at) {
                    out.push_str("_xleta.");
                    out.push_str(&upper);
                } else if column || (!called && is_cell(word)) {
                    // The writer below us reads a trimmed range, `A1:.A9`, only in capitals.
                    let (sheet, cell) = word.split_at(word.rfind('!').map_or(0, |i| i + 1));
                    out.push_str(sheet);
                    out.push_str(&cell.to_uppercase());
                } else {
                    // The writer below us knows the newer functions by their capitals.
                    out.push_str(if called && is_function(&upper) { &upper } else { word });
                }
                end
            }
            c => {
                out.push(c);
                c.len_utf8()
            }
        };
        let follows = reference.filter(|_| !spaced);
        match c {
            '(' => {
                open.push(follows.unwrap_or(from));
                reference = None;
            }
            ')' => reference = open.pop(),
            '\'' | '[' | '@' => reference = follows.or(Some(from)),
            c if is_word(c) => reference = follows.or(Some(from)),
            c if c.is_whitespace() || c == '#' => {}
            _ => reference = None,
        }
        spaced = c.is_whitespace();
        rest = &rest[taken..];
    }
    Ok(out)
}

/// Whether a text, given with its quotes, is longer than Excel takes in a formula.
fn is_long(quoted: &str) -> bool {
    let inside = quoted.get(1..quoted.len().saturating_sub(1)).unwrap_or_default();
    inside.replace("\"\"", "\"").encode_utf16().count() > LONGEST_TEXT
}

/// What stands just before a part of a formula.
#[derive(Clone, Copy, PartialEq)]
enum Before {
    /// Nothing yet, or a sign, so a value has to follow.
    Sign,
    /// The start of a function's argument, which may be left out.
    Argument,
    /// A sheet's or workbook's name, so the rest of the reference has to follow at once.
    Sheet,
    /// A number, a text, an array constant or an error.
    Constant,
    /// A name or a cell.
    Word,
    /// Something that ends in a bracket.
    Closed,
}

impl Before {
    fn is_value(self) -> bool {
        matches!(self, Self::Constant | Self::Word | Self::Closed)
    }
}

/// Whether a formula in its stored form has all its parts: brackets that close, and a value on each
/// side of every sign. A cell's formula comes with the engine's word on that; a name's does not.
pub fn is_complete(stored: &str) -> bool {
    use Before::{Argument, Closed, Constant, Sheet, Sign, Word};
    // For each open bracket: whether it holds a function's arguments.
    let mut open: Vec<bool> = Vec::new();
    let (mut before, mut at) = (Sign, 0);
    while let Some(c) = stored[at..].chars().next() {
        let rest = &stored[at..];
        let spaced = stored[..at].ends_with(char::is_whitespace);
        // Where a value can start. After another one, only a space between two references allows it.
        let starts =
            matches!(before, Sign | Argument) || (spaced && matches!(before, Word | Closed));
        let joined = !spaced && before == Sheet;
        let mut end = c.len_utf8();
        before = match c {
            c if c.is_whitespace() => before,
            '(' if !spaced && matches!(before, Word | Closed) => {
                open.push(true);
                Argument
            }
            '(' if starts => {
                open.push(false);
                Sign
            }
            ')' if before.is_value() || before == Argument => match open.pop() {
                Some(_) => Closed,
                None => return false,
            },
            ',' if open.last() == Some(&true) && before != Sign && before != Sheet => Argument,
            ',' if before.is_value() => Sign,
            '+' | '-' if before != Sheet => Sign,
            '%' if before.is_value() => Constant,
            '<' | '>' if before.is_value() => {
                let two = ["<=", "<>", ">="].iter().any(|sign| rest.starts_with(sign));
                end = if two { 2 } else { 1 };
                Sign
            }
            '*' | '/' | '^' | '&' | '=' | ':' if before.is_value() => Sign,
            '"' if matches!(before, Sign | Argument) => {
                end = quoted(rest);
                if !rest[..end].matches('"').count().is_multiple_of(2) {
                    return false;
                }
                Constant
            }
            '{' if matches!(before, Sign | Argument) => {
                end = braces(rest);
                let open_text = !rest[..end].matches('"').count().is_multiple_of(2);
                if open_text || !rest[..end].ends_with('}') {
                    return false;
                }
                Constant
            }
            '\'' if starts => {
                end = quoted(rest);
                if !rest[end..].starts_with('!') {
                    return false;
                }
                end += 1;
                Sheet
            }
            '#' if starts || joined => {
                let Some(error) = ERRORS.iter().find(|error| rest.starts_with(**error)) else {
                    return false;
                };
                end = error.len();
                // A deleted sheet leaves its error in place of its name: `#REF!$A$1`.
                let goes_on = |c| c == '#' || is_word(c);
                if *error == "#REF!" && rest[end..].starts_with(goes_on) { Sheet } else { Constant }
            }
            // A table's columns, or the workbook a sheet is in.
            '[' if starts || (!spaced && before == Word) => {
                let Some(closed) = closing(rest) else { return false };
                end = closed;
                if starts { Sheet } else { Closed }
            }
            c if is_word(c) && (starts || joined) => {
                end = rest.find(|c| !is_word(c)).unwrap_or(rest.len());
                // `1:3` is a range of rows, not two numbers.
                let row = (rest[end..].starts_with(':') || stored[..at].ends_with(':'))
                    && rest[..end].trim_matches('.').bytes().all(|b| b.is_ascii_digit());
                let digits = rest.strip_prefix('.').unwrap_or(rest);
                let number = digits.starts_with(|c: char| c.is_ascii_digit()) && !row;
                if rest[..end].ends_with('!') {
                    Sheet
                } else if number {
                    if rest[..end].ends_with(['E', 'e']) && rest[end..].starts_with(['+', '-']) {
                        // The power of `1.5E-3`.
                        let power = &rest[end + 1..];
                        end += 1 + power.find(|c| !is_word(c)).unwrap_or(power.len());
                    }
                    if before.is_value() || rest[..end].parse::<f64>().is_err() {
                        return false;
                    }
                    Constant
                } else {
                    Word
                }
            }
            _ => return false,
        };
        at += end;
    }
    before.is_value() && open.is_empty()
}

/// Whether a character belongs to a name, a function, a number or a cell address with its sheet.
pub fn is_word(c: char) -> bool {
    c.is_alphanumeric() || "_.$!\\?".contains(c)
}

/// Whether a word is a column on its own, as in `$A:$A`. It may carry its sheet's name, and the full
/// stop of a trimmed range such as `A:.A`.
fn is_column(word: &str) -> bool {
    let word = word.rsplit('!').next().unwrap_or(word).trim_matches('.');
    let letters = word.strip_prefix('$').unwrap_or(word);
    (1..=3).contains(&letters.len())
        && letters.bytes().all(|b| b.is_ascii_alphabetic())
        && letters.bytes().fold(0, |n, b| n * 26 + u32::from(b.to_ascii_uppercase() - b'A') + 1)
            <= LAST_COLUMN
}

/// Whether a word is a cell, with the same extras as a column may have.
fn is_cell(word: &str) -> bool {
    let word = word.rsplit('!').next().unwrap_or(word).trim_matches('.');
    let column = word.trim_end_matches(|c: char| c.is_ascii_digit());
    column.len() < word.len() && is_column(column.strip_suffix('$').unwrap_or(column))
}

/// Whether a function takes another function as this argument, counted from zero. `MAP` takes one as
/// its last.
fn takes_function(function: &str, index: usize, last: bool) -> bool {
    match function {
        "BYROW" | "BYCOL" => index == 1,
        "REDUCE" | "SCAN" | "MAKEARRAY" | "GROUPBY" => index == 2,
        "PIVOTBY" => index == 3,
        "MAP" => last && index > 0,
        _ => false,
    }
}

fn starts_with_column(text: &str) -> bool {
    let Some(text) = text.strip_prefix(':') else { return false };
    let end = text.find(|c| !is_word(c)).unwrap_or(text.len());
    is_column(&text[..end]) && !text[end..].starts_with('(')
}

fn ends_with_column(text: &str) -> bool {
    let Some(text) = text.strip_suffix(':') else { return false };
    is_column(&text[text.trim_end_matches(is_word).len()..])
}

/// Finds the names a formula gives to its own values with `LET` and `LAMBDA`, and the functions it
/// hands to others.
fn words(text: &str) -> Result<Words, Unwritable> {
    // For each open bracket: its place, the function before it, the argument's number and where that
    // starts.
    let mut open: Vec<(usize, String, usize, usize)> = Vec::new();
    let mut words = Words::default();
    let (mut at, mut word) = (0, "");
    while let Some(c) = text[at..].chars().next() {
        let rest = &text[at..];
        let mut next = "";
        at += match c {
            '"' | '\'' => quoted(rest),
            '{' => braces(rest),
            '[' => closing(rest).unwrap_or(rest.len()),
            '(' => {
                open.push((at, word.to_uppercase(), 0, at + 1));
                1
            }
            ')' => {
                if let Some((bracket, function, index, start)) = open.pop() {
                    words.pass(&function, index, true, &text[..at], start);
                    for own in words.variables.iter_mut().filter(|own| own.bracket == bracket) {
                        own.scope.end = at;
                    }
                }
                1
            }
            ',' => {
                if let Some((bracket, function, index, start)) = open.last_mut() {
                    words.pass(function, *index, false, &text[..at], *start);
                    if function == "LET" && !index.is_multiple_of(2) {
                        // The value ends here, and the name starts to stand for it.
                        let mut own = words.variables.iter_mut().rev();
                        if let Some(own) = own.find(|own| own.bracket == *bracket) {
                            own.scope.start = at;
                        }
                    }
                    if function == "LAMBDA" || (function == "LET" && index.is_multiple_of(2)) {
                        let name = text[*start..at].trim().to_lowercase();
                        if name.starts_with('[') {
                            return Err(Unwritable::Optional);
                        }
                        let value = text[at + 1..].trim_start().get(..7);
                        let function = function == "LET"
                            && value.is_some_and(|value| value.eq_ignore_ascii_case("LAMBDA("));
                        words.variables.push(Variable {
                            name,
                            function,
                            at: first(text, *start),
                            bracket: *bracket,
                            // Until its bracket closes, a name reaches the end of the formula.
                            scope: at..text.len(),
                        });
                    }
                    (*index, *start) = (*index + 1, at + 1);
                }
                1
            }
            c if is_word(c) => {
                let end = rest.find(|c| !is_word(c)).unwrap_or(rest.len());
                next = &rest[..end];
                end
            }
            c => c.len_utf8(),
        };
        word = next;
    }
    Ok(words)
}

impl Words {
    /// Notes an argument, from `start` to the end of `text`, when it is a function's name alone.
    fn pass(&mut self, function: &str, index: usize, last: bool, text: &str, start: usize) {
        if takes_function(function, index, last)
            && is_function(&text[start..].trim().to_uppercase())
        {
            self.passed.push(first(text, start));
        }
    }
}

/// The place of the first character from `start` on that is not a space.
fn first(text: &str, start: usize) -> usize {
    text.len() - text[start..].trim_start().len()
}

/// The length of the reference, name or call that starts `text`, with its range if it has one.
fn operand(text: &str) -> usize {
    let mut at = 0;
    while let Some(c) = text[at..].chars().next() {
        let rest = &text[at..];
        at += match c {
            '"' | '\'' => quoted(rest),
            '{' => braces(rest),
            '[' => closing(rest).unwrap_or(rest.len()),
            '(' => call(rest),
            ':' | '#' => 1,
            // The sign of a spilled range may stand apart: `A1 #`.
            ' ' if at > 0 && rest.trim_start().starts_with('#') => 1,
            c if is_word(c) => c.len_utf8(),
            _ => break,
        };
    }
    at
}

/// The length of the round brackets that start `text`.
fn call(text: &str) -> usize {
    let (mut at, mut depth) = (0, 0);
    while let Some(c) = text[at..].chars().next() {
        let rest = &text[at..];
        at += match c {
            '"' | '\'' => quoted(rest),
            '[' => closing(rest).unwrap_or(rest.len()),
            c => c.len_utf8(),
        };
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            break;
        }
    }
    at
}

/// The length of the quoted text or sheet name that starts `text`. A doubled quote is part of it.
pub fn quoted(text: &str) -> usize {
    let quote = &text[..1];
    let mut at = 1;
    while let Some(end) = text[at..].find(quote) {
        at += end + 1;
        if !text[at..].starts_with(quote) {
            return at;
        }
        at += 1;
    }
    text.len()
}

/// The length of the array constant that starts `text`.
pub fn braces(text: &str) -> usize {
    let mut at = 1;
    while let Some(c) = text[at..].chars().next() {
        at += if c == '"' { quoted(&text[at..]) } else { c.len_utf8() };
        if c == '}' {
            break;
        }
    }
    at
}

/// The length of the bracketed run that starts `text`, or `None` when it never closes. In a column name `'` escapes the next
/// character, so `['[draft']]` is one name.
pub fn closing(text: &str) -> Option<usize> {
    let mut depth = 0;
    let mut escaped = false;
    for (i, c) in text.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\'' => escaped = true,
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(text: &str) -> Result<String, Unwritable> {
        let table = Table {
            name: "Orders".into(),
            range: "A1:D9".parse().unwrap(),
            columns: vec![],
            totals: false,
            banded: false,
            filters: Vec::new(),
        };
        stored(text, CellPos::new(4, 4), &[table])
    }

    #[test]
    fn this_row_references_name_their_table() {
        assert_eq!(
            store("=[@Units]*[@[Unit price]]").unwrap(),
            "Orders[[#This Row],[Units]]*Orders[[#This Row],[Unit price]]"
        );
        assert_eq!(store("=SUM(Orders[@])").unwrap(), "SUM(Orders[#This Row])");
        assert_eq!(store("=Orders[@Units]").unwrap(), "Orders[[#This Row],[Units]]");
        assert_eq!(store("=SUM([@[Jan]:[Mar]])").unwrap(), "SUM(Orders[[#This Row],[Jan]:[Mar]])");
        let outside = stored("=[@Units]", CellPos::new(31, 1), &[]);
        assert_eq!(outside, Err(Unwritable::NoTable));
    }

    #[test]
    fn text_and_sheet_names_keep_their_signs() {
        let same = "\"[@x] a@b \"\"@\"\"\"&'a@b [1]'!A1&Orders['@code]";
        assert_eq!(store(same).unwrap(), same);
    }

    #[test]
    fn a_column_without_its_table_gets_the_table_around_it() {
        assert_eq!(store("=SUM([Units])").unwrap(), "SUM(Orders[Units])");
        assert_eq!(store("=[Plan.xlsx]Costs!A1").unwrap(), "[Plan.xlsx]Costs!A1");
    }

    #[test]
    fn one_value_from_a_range_is_written_as_a_function() {
        assert_eq!(store("=@A1:A9*2").unwrap(), "SINGLE(A1:A9)*2");
        assert_eq!(store("=@ {1,2}").unwrap(), "SINGLE({1,2})");
        assert_eq!(store("=@"), Err(Unwritable::LoneAt));
        assert_eq!(store("=@+1"), Err(Unwritable::LoneAt));
        assert_eq!(store("=-@'a b'!A:A+1").unwrap(), "-SINGLE('a b'!A:A)+1");
        assert_eq!(store("=@INDEX(A1:A9,(B1))&\"@\"").unwrap(), "SINGLE(INDEX(A1:A9,(B1)))&\"@\"");
    }

    #[test]
    fn a_spilled_range_is_written_as_a_function() {
        assert_eq!(store("=SUM(C1#)*2").unwrap(), "SUM(ANCHORARRAY(C1))*2");
        assert_eq!(store("=1+'it''s'!$C$1#").unwrap(), "1+ANCHORARRAY('it''s'!$C$1)");
        assert_eq!(store("=IF(A1,#N/A,Plan!#REF!)").unwrap(), "IF(A1,#N/A,Plan!#REF!)");
        assert_eq!(store("=@C1#").unwrap(), "SINGLE(ANCHORARRAY(C1))");
        assert_eq!(store("=@C1 #").unwrap(), "SINGLE(ANCHORARRAY(C1))");
        assert_eq!(store("=1+A1 #*2").unwrap(), "1+ANCHORARRAY(A1)*2");
        assert_eq!(store("=SUM(B1,(A1)#)").unwrap(), "SUM(B1,ANCHORARRAY((A1)))");
        assert_eq!(
            store("=SUM(INDEX('a)b'!A1:A3,MAX(1,2))#)").unwrap(),
            "SUM(ANCHORARRAY(INDEX('a)b'!A1:A3,MAX(1,2))))"
        );
        assert_eq!(store("=IF(A1, #N/A)+Plan!A1#").unwrap(), "IF(A1, #N/A)+ANCHORARRAY(Plan!A1)");
        for text in ["=#", "=1+#", "=\"a\"#", "={1}#"] {
            assert_eq!(store(text), Err(Unwritable::LoneSpill), "{text}");
        }
    }

    #[test]
    fn a_formulas_own_names_are_marked() {
        assert_eq!(store("=LET(x,1,X+\"x\"&x1)").unwrap(), "LET(_xlpm.x,1,_xlpm.X+\"x\"&X1)");
        assert_eq!(
            store("=LET(a,LAMBDA(n, m,n*m),b,2,a(b,3))").unwrap(),
            "LET(_xlpm.a,LAMBDA(_xlpm.n, _xlpm.m,_xlpm.n*_xlpm.m),_xlpm.b,2,_xlpm.a(_xlpm.b,3))"
        );
    }

    #[test]
    fn functions_keep_their_place_beside_names_like_theirs() {
        assert_eq!(store("=LET(n,3,N(A1)+n)").unwrap(), "LET(_xlpm.n,3,N(A1)+_xlpm.n)");
        assert_eq!(
            store("=let(n,lambda(x,x),n(2))").unwrap(),
            "LET(_xlpm.n,LAMBDA(_xlpm.x,_xlpm.x),_xlpm.n(2))"
        );
        assert_eq!(store("=xlookup(a1,b1:b2,c1:c2)").unwrap(), "XLOOKUP(A1,B1:B2,C1:C2)");
        assert_eq!(store("=LAMBDA(x,[y],x)(1)"), Err(Unwritable::Optional));
    }

    #[test]
    fn a_formulas_own_names_end_with_their_brackets() {
        assert_eq!(
            store("=LET(Rate,2,@Rate*3)+Rate").unwrap(),
            "LET(_xlpm.Rate,2,SINGLE(_xlpm.Rate)*3)+Rate"
        );
        assert_eq!(
            store("=x+LAMBDA(x,LET(y,x,y))(y)").unwrap(),
            "x+LAMBDA(_xlpm.x,LET(_xlpm.y,_xlpm.x,_xlpm.y))(y)"
        );
    }

    #[test]
    fn a_let_name_starts_after_its_value() {
        assert_eq!(
            store("=LET(Rate,Rate*2,Rate+1)").unwrap(),
            "LET(_xlpm.Rate,Rate*2,_xlpm.Rate+1)"
        );
        assert_eq!(
            store("=LET(a,Rate*2, Rate,3,a+Rate)").unwrap(),
            "LET(_xlpm.a,Rate*2, _xlpm.Rate,3,_xlpm.a+_xlpm.Rate)"
        );
    }

    #[test]
    fn a_function_handed_to_another_is_marked() {
        assert_eq!(store("=BYROW(A1:C3, sum)").unwrap(), "BYROW(A1:C3, _xleta.SUM)");
        assert_eq!(
            store("=GROUPBY(A1:A9,B1:B9,SUM,,0)").unwrap(),
            "GROUPBY(A1:A9,B1:B9,_xleta.SUM,,0)"
        );
        assert_eq!(store("=MAP(Rate,B1:B9,MAX)").unwrap(), "MAP(Rate,B1:B9,_xleta.MAX)");
        assert_eq!(
            store("=BYROW(A1:C3,LAMBDA(row,SUM(row)))").unwrap(),
            "BYROW(A1:C3,LAMBDA(_xlpm.row,SUM(_xlpm.row)))"
        );
    }

    #[test]
    fn a_text_past_excels_limit_is_refused() {
        let text = |length| format!("=\"{}\"&A1", "é".repeat(length));
        assert!(store(&text(255)).is_ok());
        assert_eq!(store(&text(256)), Err(Unwritable::LongText));
        assert!(store(&format!("=\"{}\"", "\"\"".repeat(255))).is_ok());
        assert_eq!(
            store(&format!("={{1,\"a\",\"{}\"}}", "x".repeat(256))),
            Err(Unwritable::LongText)
        );
    }

    #[test]
    fn a_line_break_is_one_character() {
        assert_eq!(store("=1+\r\n2+\r3").unwrap(), "1+\n2+\n3");
    }

    #[test]
    fn cells_are_written_in_capitals() {
        assert_eq!(
            store("=sum(a1:.a3,Plan!$b$2,b:.b)+tax2026x").unwrap(),
            "SUM(A1:.A3,Plan!$B$2,B:.B)+tax2026x"
        );
    }

    #[test]
    fn errors_and_whole_columns_are_not_a_formulas_own_names() {
        assert_eq!(
            store("=LET(n,A1,IF(n>0,n,#N/A))").unwrap(),
            "LET(_xlpm.n,A1,IF(_xlpm.n>0,_xlpm.n,#N/A))"
        );
        assert_eq!(
            store("=LET(a,1,SUM(A:A,Plan!$A:A,'b c'!A:.A)+a)").unwrap(),
            "LET(_xlpm.a,1,SUM(A:A,Plan!$A:A,'b c'!A:.A)+_xlpm.a)"
        );
        assert_eq!(
            store("=LET(a,A1,SUM(a:INDEX(B:B,3)))").unwrap(),
            "LET(_xlpm.a,A1,SUM(_xlpm.a:INDEX(B:B,3)))"
        );
    }

    #[test]
    fn a_table_or_function_beside_a_name_like_it_keeps_its_own() {
        assert_eq!(
            store("=LET(orders,Orders[Units],SUM(orders))").unwrap(),
            "LET(_xlpm.orders,Orders[Units],SUM(_xlpm.orders))"
        );
        assert_eq!(
            store("=LET(npv,NPV(0.1,D1:D3),npv+1)").unwrap(),
            "LET(_xlpm.npv,NPV(0.1,D1:D3),_xlpm.npv+1)"
        );
        assert_eq!(store("=LAMBDA(f,f(2))(Double)").unwrap(), "LAMBDA(_xlpm.f,_xlpm.f(2))(Double)");
    }

    #[test]
    fn a_formula_with_a_part_missing_is_not_complete() {
        for text in [
            "",
            " ",
            "SUM(",
            "1+",
            "*2",
            "1*/2",
            "A1)",
            "()",
            "(1,)",
            "\"a",
            "\"a\"\"",
            "'a!A1",
            "{1",
            "Orders[",
            "A1:",
            "#",
            "1<",
            "1 000",
            "Rate\"x\"",
            "SUM(1 2)",
            "A1 \"x\"",
            "1 A1",
            "'a b'",
            "'a b'! A1",
            "Plan!",
            "{1}{2}",
            "Rate{1}",
            "{\"a}",
            "2x",
            "1.2.3",
            "1E",
            "1E-",
            "1E-3.5",
        ] {
            assert!(!is_complete(text), "{text}");
        }
        for text in [
            "Plan!$A$1:$B$2,'b ''c'!D1",
            "-(1+2)%*-1.5E-3>=A1",
            "IF(A1<>\"\",,#N/A)&\"a\"\"b\"",
            "RAND()+LAMBDA(x, x)(1)",
            "SUM(Orders[[#This Row],[Units]], {1,2;3,4})",
            "Plan!#REF!",
            "#REF!$A$1:$B$2",
            ".5+1.5e+3-2.",
            "SUM(1:3,Plan!$1:$3,1:.3)",
            "SUM(#REF!#REF!)",
            "'a b'!#REF!+1",
            "A1:C3 B1:B9",
            "SUM(A:C 1:3)",
            "SUM(A1:C3 (B1:B9))",
            "[Plan.xlsx]Costs!A1",
            "IF(A1,,)+PI()%",
            "Orders[Units] Orders[[#Totals],[Units]]",
            "$A$1:.$A$9",
        ] {
            assert!(is_complete(text), "{text}");
        }
    }

    #[test]
    fn unfinished_text_is_left_alone() {
        for text in ["\"open", "Orders[", "[", "[é", "'open", "{1", "SUM("] {
            assert_eq!(store(text).unwrap(), text);
        }
    }

    #[test]
    fn a_formula_past_excels_limit_is_refused() {
        assert_eq!(store(&"1+".repeat(5000)), Err(Unwritable::TooLong));
    }
}
