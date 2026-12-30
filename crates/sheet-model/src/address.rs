//! Cell addresses inside one sheet, in A1 notation. Rows and columns are one-based, so `A1` is
//! row 1, column 1.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// The most rows a sheet can have, as in Excel.
pub const MAX_ROWS: u32 = 1_048_576;
/// The most columns a sheet can have, as in Excel (`XFD`).
pub const MAX_COLS: u32 = 16_384;

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AddressError {
    #[error("`{0}` is not a cell address, such as `B4`")]
    Cell(String),
    #[error("`{0}` is not a range, such as `B4:F4`")]
    Range(String),
}

/// One cell of a sheet. Orders by row, then by column, which is the order cells are written in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub struct CellPos {
    pub row: u32,
    pub col: u32,
}

impl CellPos {
    pub const fn new(row: u32, col: u32) -> Self {
        Self { row, col }
    }
}

impl fmt::Display for CellPos {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", col_name(self.col), self.row)
    }
}

impl FromStr for CellPos {
    type Err = AddressError;

    /// Reads a plain address in capitals, without `$` signs or a sheet name.
    fn from_str(s: &str) -> Result<Self, AddressError> {
        let bad = || AddressError::Cell(s.to_string());
        let split = s.find(|c: char| !c.is_ascii_uppercase()).ok_or_else(bad)?;
        let (letters, digits) = s.split_at(split);
        let col = col_number(letters).ok_or_else(bad)?;
        if digits.starts_with('0') || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return Err(bad());
        }
        let row = digits.parse().ok().filter(|r| (1..=MAX_ROWS).contains(r)).ok_or_else(bad)?;
        Ok(Self { row, col })
    }
}

impl From<CellPos> for String {
    fn from(pos: CellPos) -> Self {
        pos.to_string()
    }
}

impl TryFrom<String> for CellPos {
    type Error = AddressError;
    fn try_from(s: String) -> Result<Self, AddressError> {
        s.parse()
    }
}

/// A rectangle of cells, both corners included. `start` is the top left corner.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub struct CellRange {
    pub start: CellPos,
    pub end: CellPos,
}

impl CellRange {
    /// The rectangle between two corners, given in any order.
    pub fn new(a: CellPos, b: CellPos) -> Self {
        Self {
            start: CellPos::new(a.row.min(b.row), a.col.min(b.col)),
            end: CellPos::new(a.row.max(b.row), a.col.max(b.col)),
        }
    }

    pub fn cell(pos: CellPos) -> Self {
        Self { start: pos, end: pos }
    }

    pub fn rows(&self) -> u32 {
        self.end.row - self.start.row + 1
    }

    pub fn cols(&self) -> u32 {
        self.end.col - self.start.col + 1
    }

    pub fn contains(&self, pos: CellPos) -> bool {
        (self.start.row..=self.end.row).contains(&pos.row)
            && (self.start.col..=self.end.col).contains(&pos.col)
    }

    pub fn overlaps(&self, other: &Self) -> bool {
        self.start.row <= other.end.row
            && other.start.row <= self.end.row
            && self.start.col <= other.end.col
            && other.start.col <= self.end.col
    }

    /// Every cell, row by row.
    pub fn cells(self) -> impl Iterator<Item = CellPos> {
        (self.start.row..=self.end.row)
            .flat_map(move |r| (self.start.col..=self.end.col).map(move |c| CellPos::new(r, c)))
    }
}

impl fmt::Display for CellRange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.start == self.end {
            return self.start.fmt(f);
        }
        write!(f, "{}:{}", self.start, self.end)
    }
}

impl FromStr for CellRange {
    type Err = AddressError;

    /// Reads `B4:F9`, or `B4` for a range of one cell.
    fn from_str(s: &str) -> Result<Self, AddressError> {
        let (a, b) = s.split_once(':').unwrap_or((s, s));
        match (a.parse(), b.parse()) {
            (Ok(a), Ok(b)) => Ok(Self::new(a, b)),
            _ => Err(AddressError::Range(s.to_string())),
        }
    }
}

impl From<CellRange> for String {
    fn from(range: CellRange) -> Self {
        range.to_string()
    }
}

impl TryFrom<String> for CellRange {
    type Error = AddressError;
    fn try_from(s: String) -> Result<Self, AddressError> {
        s.parse()
    }
}

/// The letters of a one-based column: 1 is `A`, 28 is `AB`.
pub fn col_name(mut col: u32) -> String {
    let mut letters = Vec::new();
    while col > 0 {
        col -= 1;
        letters.push(b'A' + (col % 26) as u8);
        col /= 26;
    }
    letters.iter().rev().map(|&b| b as char).collect()
}

/// The one-based column that capital letters name, if there is one.
pub fn col_number(letters: &str) -> Option<u32> {
    if letters.is_empty() || letters.len() > 3 {
        return None;
    }
    let mut col = 0;
    for b in letters.bytes() {
        if !b.is_ascii_uppercase() {
            return None;
        }
        col = col * 26 + u32::from(b - b'A' + 1);
    }
    (col <= MAX_COLS).then_some(col)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_count_like_excel() {
        for (n, name) in [(1, "A"), (26, "Z"), (27, "AA"), (702, "ZZ"), (703, "AAA")] {
            assert_eq!(col_name(n), name);
            assert_eq!(col_number(name), Some(n));
        }
        assert_eq!(col_name(MAX_COLS), "XFD");
        assert_eq!(col_number("XFD"), Some(MAX_COLS));
        assert_eq!(col_number("XFE"), None);
    }

    #[test]
    fn addresses_round_trip() {
        for a1 in ["A1", "B4", "XFD1048576"] {
            assert_eq!(a1.parse::<CellPos>().unwrap().to_string(), a1);
        }
        for bad in ["", "A", "1", "A0", "A01", "a1", "$A$1", "A1048577", "XFE1", "A+1", "A1B"] {
            assert!(bad.parse::<CellPos>().is_err(), "{bad}");
        }
    }

    #[test]
    fn ranges_put_their_corners_in_order() {
        let range: CellRange = "C5:B2".parse().unwrap();
        assert_eq!(range.to_string(), "B2:C5");
        assert_eq!((range.rows(), range.cols()), (4, 2));
        assert_eq!(range.cells().count(), 8);
        assert_eq!("B4".parse::<CellRange>().unwrap().to_string(), "B4");
        assert!("B4:".parse::<CellRange>().is_err());
        assert!(range.overlaps(&"C5:D9".parse().unwrap()));
        assert!(!range.overlaps(&"D2:D9".parse().unwrap()));
    }
}
