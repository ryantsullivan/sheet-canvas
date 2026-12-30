//! References as the JSON files write them: a range with its sheet, such as `Plan!B4:D4`, and the
//! names that formulas can use.

use std::fmt;
use std::str::FromStr;

use crate::address::{col_name, col_number};
use crate::{CellPos, CellRange, MAX_ROWS};

/// A range and the name of its sheet.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SheetRange {
    pub sheet: String,
    pub range: CellRange,
}

impl FromStr for SheetRange {
    type Err = String;

    /// Reads `Plan!B4:D4` or `'Unit costs'!$B$4`. A `$` is allowed and changes nothing.
    fn from_str(text: &str) -> Result<Self, String> {
        let bad = || format!("`{text}` is not a range with its sheet, such as `Plan!B4:D4`");
        let (sheet, range) = text.rsplit_once('!').ok_or_else(bad)?;
        let sheet = match sheet.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
            Some(quoted) => {
                let name = quoted.replace("''", "'");
                // Every quote inside must have been doubled.
                if name.replace('\'', "''") != quoted {
                    return Err(bad());
                }
                name
            }
            None if is_plain(sheet) => sheet.to_string(),
            None => return Err(bad()),
        };
        let range = range.replace('$', "").parse().map_err(|_| bad())?;
        Ok(Self { sheet, range })
    }
}

impl fmt::Display for SheetRange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}!{}", quoted(&self.sheet), self.range)
    }
}

impl SheetRange {
    /// The range as a formula that stays on it wherever it is used: `=Plan!$B$4:$D$4`.
    pub fn held(&self) -> String {
        let held = |pos: CellPos| format!("${}${}", col_name(pos.col), pos.row);
        let CellRange { start, end } = self.range;
        let sheet = quoted(&self.sheet);
        match start == end {
            true => format!("={sheet}!{}", held(start)),
            false => format!("={sheet}!{}:{}", held(start), held(end)),
        }
    }
}

/// The formula of a defined name, from what the workbook file says it refers to. A range means the
/// same cells with and without `$`, and only a held one stays on them in every cell that uses the name.
pub fn name_formula(refers_to: &str) -> String {
    match refers_to.parse::<SheetRange>() {
        _ if refers_to.starts_with('=') => refers_to.to_string(),
        Ok(range) => range.held(),
        Err(_) => held_lines(refers_to).unwrap_or_else(|| format!("={refers_to}")),
    }
}

/// Whole columns or rows, such as `Plan!B:D` or `Plan!2:2`, held in place.
fn held_lines(text: &str) -> Option<String> {
    let (sheet, lines) = text.rsplit_once('!')?;
    let (from, to) = lines.split_once(':')?;
    let bare = |part: &str| part.strip_prefix('$').unwrap_or(part).to_ascii_uppercase();
    let (from, to) = (bare(from), bare(to));
    let is_column = |part: &str| col_number(part).is_some();
    let is_row = |part: &str| part.parse().is_ok_and(|row: u32| (1..=MAX_ROWS).contains(&row));
    let is_whole = is_column(&from) && is_column(&to) || is_row(&from) && is_row(&to);
    let has_sheet = format!("{sheet}!A1").parse::<SheetRange>().is_ok();
    (is_whole && has_sheet).then(|| format!("={sheet}!${from}:${to}"))
}

/// A sheet's name as a formula writes it, in quotes when it needs them.
pub fn quoted(sheet: &str) -> String {
    if is_plain(sheet) && !reads_as_address(sheet) {
        sheet.to_string()
    } else {
        format!("'{}'", sheet.replace('\'', "''"))
    }
}

/// Whether a sheet's name could stand in a formula without quotes, its look aside.
fn is_plain(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.'))
}

/// Whether a name can be given to a cell, a range or a table, by Excel's rules.
pub fn is_name(text: &str) -> bool {
    text.len() <= 255
        && text.starts_with(|c: char| c.is_ascii_alphabetic() || matches!(c, '_' | '\\'))
        && text[1..].chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.'))
        && !reads_as_address(text)
}

/// Whether a formula would take a word for a cell, in A1 or in R1C1 style.
fn reads_as_address(word: &str) -> bool {
    let word = word.to_ascii_uppercase();
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    let letters = word.bytes().take_while(u8::is_ascii_uppercase).count();
    let (col, row) = word.split_at(letters);
    let a1 = col_number(col).is_some()
        && !row.is_empty()
        && digits(row)
        && row.parse().is_ok_and(|row: u32| row <= MAX_ROWS);
    let r1c1 = match word.strip_prefix('R') {
        Some(rest) => {
            let (row, col) = rest.split_once('C').unwrap_or((rest, ""));
            digits(row) && digits(col)
        }
        None => word.strip_prefix('C').is_some_and(digits),
    };
    a1 || r1c1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_stays_on_its_cells() {
        for (refers_to, formula) in [
            ("Plan!B4:D4", "=Plan!$B$4:$D$4"),
            ("Plan!B:$d", "=Plan!$B:$D"),
            ("'Unit costs'!2:2", "='Unit costs'!$2:$2"),
            ("Plan!B:2", "=Plan!B:2"),
            ("=Plan!B:B*2", "=Plan!B:B*2"),
            ("Stations[Bikes]", "=Stations[Bikes]"),
        ] {
            assert_eq!(name_formula(refers_to), formula);
        }
    }

    #[test]
    fn ranges_round_trip_with_their_sheets() {
        for (text, sheet, back) in [
            ("Plan!B4:D4", "Plan", "Plan!B4:D4"),
            ("Plan!$D$4:B4", "Plan", "Plan!B4:D4"),
            ("'Unit costs'!B4", "Unit costs", "'Unit costs'!B4"),
            ("'It''s!'!A1", "It's!", "'It''s!'!A1"),
            ("'Q1'!A1", "Q1", "'Q1'!A1"),
            ("'Plan'!A1", "Plan", "Plan!A1"),
        ] {
            let range: SheetRange = text.parse().unwrap();
            assert_eq!(range.sheet, sheet);
            assert_eq!(range.to_string(), back);
        }
        for bad in ["B4", "Plan!", "!B4", "Unit costs!B4", "'It's'!A1", "Plan!B", "'Plan!A1"] {
            assert!(bad.parse::<SheetRange>().is_err(), "{bad}");
        }
    }

    #[test]
    fn names_never_read_as_addresses() {
        for good in ["BikesStart", "Rate1", "XFE1", "Rows", "Cost", "_x", "\\a", "A1048577", "a.b"]
        {
            assert!(is_name(good), "{good}");
        }
        for bad in
            ["", "q1", "FY27", "TAX2027", "R1C1", "r", "C", "rc", "R2", "c9", "a b", "1a", "é"]
        {
            assert!(!is_name(bad), "{bad}");
        }
    }
}
