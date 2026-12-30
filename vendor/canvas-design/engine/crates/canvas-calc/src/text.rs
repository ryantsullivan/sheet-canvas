//! Formula text before IronCalc reads it: the names of sheets, tables and columns spelled as they were
//! defined, since Excel takes them in any case and IronCalc does not.

use std::borrow::Cow;
use std::collections::HashMap;

use ironcalc_base::types::Table;

use crate::refs::Problem;

/// The formula with the names in it spelled as defined. A reference across several sheets
/// (`Jan:Mar!A1`) is refused: IronCalc takes it for one value. `here` is the table the formula is in, for
/// `[@Amount]`; IronCalc takes only the long form, `Sales[[#This Row],[Amount]]`.
pub(crate) fn canonical<'a>(
    text: &'a str,
    sheets: impl Iterator<Item = &'a str> + Clone,
    tables: &HashMap<String, Table>,
    here: Option<&Table>,
) -> Result<Cow<'a, str>, Problem> {
    if !text.contains(['!', '[']) {
        return Ok(Cow::Borrowed(text));
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    // Whether the reference just read named its sheet, as the first half of Data!A1:Data!B2 does.
    let mut sheet_named = false;
    while let Some(&c) = chars.get(at) {
        let start = at;
        if c == '"' || c == '\'' {
            at += 1;
            let mut inside = String::new();
            while let Some(&next) = chars.get(at) {
                at += 1;
                if next == c {
                    if chars.get(at) != Some(&c) {
                        break;
                    }
                    at += 1;
                }
                inside.push(next);
            }
            if c == '\'' && lost(&chars, at) {
                at += 1;
            } else if c == '\'' && chars.get(at) == Some(&'!') {
                put_sheet(&inside, sheets.clone(), &mut out, sheet_named)?;
                sheet_named = true;
                out.push('!');
                at += 1;
            } else {
                out.extend(&chars[start..at]);
            }
        } else if is_name(c) {
            while chars.get(at).is_some_and(|c| is_name(*c)) {
                at += 1;
            }
            let word: String = chars[start..at].iter().collect();
            match chars.get(at) {
                Some('!') if lost(&chars, at) => {
                    at += 1;
                    continue;
                }
                Some('!') => {
                    put_sheet(&word, sheets.clone(), &mut out, sheet_named)?;
                    sheet_named = true;
                    out.push('!');
                    at += 1;
                    // The cell, name or range it is the sheet of.
                    while let Some(c) = chars.get(at).filter(|c| is_name(**c)) {
                        out.push(*c);
                        at += 1;
                    }
                    continue;
                }
                Some('[') => {
                    let table = tables.values().find(|t| same(&t.name, &word));
                    out.push_str(table.map_or(&word, |t| &t.name));
                    at = put_columns(&chars, at, table, &mut out);
                }
                _ => out.push_str(&word),
            }
            sheet_named = false;
        } else {
            sheet_named &= c == ':';
            if c == '[' {
                out.push_str(here.map_or("", |t| &t.name));
                at = put_columns(&chars, at, here, &mut out);
            } else if c == '#' && ends_error(&chars[at..]) > 0 {
                // #REF! is not a sheet.
                at += ends_error(&chars[at..]);
                out.extend(&chars[start..at]);
            } else {
                out.push(c);
                at += 1;
            }
        }
    }
    Ok(Cow::Owned(out))
}

/// How long the error written at the start is, or 0.
fn ends_error(chars: &[char]) -> usize {
    const ERRORS: [&str; 9] =
        ["#NULL!", "#DIV/0!", "#VALUE!", "#REF!", "#NAME?", "#NUM!", "#N/A", "#SPILL!", "#CALC!"];
    let starts = |error: &&str| {
        chars.len() >= error.len()
            && error.chars().zip(chars).all(|(a, b)| a == b.to_ascii_uppercase())
    };
    ERRORS.into_iter().find(starts).map_or(0, str::len)
}

/// Whether the `!` at a place comes before `#REF!`: the cell is gone, and IronCalc takes no sheet there.
fn lost(chars: &[char], at: usize) -> bool {
    chars.get(at) == Some(&'!') && ends_error(&chars[at + 1..]) > 0
}

fn is_name(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '.' | '$' | '\\' | '?')
}

fn same(a: &str, b: &str) -> bool {
    a == b || a.to_lowercase() == b.to_lowercase()
}

fn put_sheet<'a>(
    name: &str,
    mut sheets: impl Iterator<Item = &'a str>,
    out: &mut String,
    sheet_named: bool,
) -> Result<(), Problem> {
    if name.contains(':') || (out.ends_with(':') && !sheet_named) {
        return Err(Problem::unsupported("References across several sheets are not supported."));
    }
    let name = sheets.find(|sheet| same(sheet, name)).unwrap_or(name);
    out.push('\'');
    out.push_str(&name.replace('\'', "''"));
    out.push('\'');
    Ok(())
}

/// Copy what is in the brackets that open at `at`, and say where they end.
fn put_columns(chars: &[char], mut at: usize, table: Option<&Table>, out: &mut String) -> usize {
    let mut depth = 0;
    // [@Amount] and [@[Unit price]:[Total]] say more shortly [[#This Row],[Amount]].
    let own_row = chars.get(at + 1) == Some(&'@');
    if own_row && chars.get(at + 2) == Some(&']') {
        out.push_str("[#This Row]");
        return at + 3;
    }
    let bare = own_row && chars.get(at + 2) != Some(&'[');
    if own_row {
        out.push_str("[[#This Row],");
        out.push_str(if bare { "[" } else { "" });
        depth = 1;
        at += 2;
    }
    while let Some(&c) = chars.get(at) {
        match c {
            '[' => depth += 1,
            ']' => depth -= 1,
            _ => {}
        }
        if bare && depth == 0 {
            out.push(']');
        }
        if c == '[' || c == ']' || matches!(c, ':' | ',' | ' ' | '@' | '#') {
            out.push(c);
            at += 1;
            if depth == 0 {
                break;
            }
            continue;
        }
        // Up to the bracket that ends it. ' stands before a character with a meaning of its own.
        let start = at;
        while let Some(&c) = chars.get(at).filter(|c| !matches!(c, '[' | ']')) {
            at += if c == '\'' { 2 } else { 1 };
        }
        at = at.min(chars.len());
        let raw: String = chars[start..at].iter().collect();
        // [#This Row], [#Totals] and the like are not columns.
        let column = table.filter(|_| !out.ends_with('#')).and_then(|t| {
            let known = |exact: bool| {
                t.columns.iter().find(|column| {
                    let written = escaped(&column.name);
                    if exact { written == raw } else { same(&written, &raw) }
                })
            };
            known(true).or_else(|| known(false))
        });
        match column {
            Some(column) => out.push_str(&escaped(&column.name)),
            None => out.push_str(&raw),
        }
    }
    at
}

/// A column's name as it is written between brackets.
fn escaped(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        if matches!(c, '[' | ']' | '#' | '\'' | '@') {
            out.push('\'');
        }
        out.push(c);
    }
    out
}
