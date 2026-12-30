//! What goes into the calculation and what comes out, with nothing of IronCalc in it.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::hash::{BuildHasherDefault, Hasher};

use serde::de::Error as _;
use serde::ser::SerializeMap as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// The last row of a sheet, as in Excel.
pub const LAST_ROW: u32 = 1_048_576;
/// The last column of a sheet (XFD), as in Excel.
pub const LAST_COLUMN: u32 = 16_384;

/// The hasher of maps by cells and ranges. Those are a few small numbers, and hundreds of thousands of
/// them are looked up at a time, which takes much longer with the one that maps have by default.
#[derive(Clone, Copy, Default)]
pub(crate) struct Quick(u64);

impl Hasher for Quick {
    fn write(&mut self, bytes: &[u8]) {
        bytes.iter().for_each(|byte| self.write_u32(u32::from(*byte)));
    }

    fn write_u32(&mut self, number: u32) {
        self.0 = (self.0.rotate_left(5) ^ u64::from(number)).wrapping_mul(0x517c_c1b7_2722_0a95);
    }

    fn finish(&self) -> u64 {
        // A map picks a place by the last bits, and the first ones are mixed best.
        self.0.rotate_left(26)
    }
}

pub(crate) type QuickMap<K, V> = HashMap<K, V, BuildHasherDefault<Quick>>;
pub(crate) type QuickSet<K> = HashSet<K, BuildHasherDefault<Quick>>;

/// One cell: the sheet's position in the workbook from 0, and its row and column from 1 (A1 is 1, 1).
/// Cells order by sheet, then row, then column.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Cell {
    pub sheet: u32,
    pub row: u32,
    pub col: u32,
}

impl Cell {
    pub fn new(sheet: u32, row: u32, col: u32) -> Self {
        Self { sheet, row, col }
    }
}

/// A rectangle of cells on one sheet, corners included.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Range {
    pub sheet: u32,
    pub top: u32,
    pub left: u32,
    pub bottom: u32,
    pub right: u32,
}

impl Range {
    /// The rectangle between two corners, given in any order.
    pub fn new(sheet: u32, a: (u32, u32), b: (u32, u32)) -> Self {
        Self {
            sheet,
            top: a.0.min(b.0),
            left: a.1.min(b.1),
            bottom: a.0.max(b.0),
            right: a.1.max(b.1),
        }
    }

    pub fn contains(&self, cell: Cell) -> bool {
        self.sheet == cell.sheet
            && (self.top..=self.bottom).contains(&cell.row)
            && (self.left..=self.right).contains(&cell.col)
    }

    pub fn is_cell(&self) -> bool {
        self.top == self.bottom && self.left == self.right
    }
}

impl From<Cell> for Range {
    fn from(c: Cell) -> Self {
        Self::new(c.sheet, (c.row, c.col), (c.row, c.col))
    }
}

/// Why a cell has no value. The first nine are Excel's; the last three are ours, so that a value we
/// could not compute is never mistaken for one Excel would show.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ErrorKind {
    Null,
    Div0,
    Value,
    Ref,
    Name,
    Num,
    Na,
    Spill,
    Calc,
    /// The cell depends on itself.
    Circular,
    /// The formula uses something Excel has and this engine lacks.
    Unsupported,
    /// The formula cannot be read, or a function has the wrong number of arguments.
    Unreadable,
}

impl ErrorKind {
    const ALL: [(ErrorKind, &'static str); 12] = [
        (ErrorKind::Null, "#NULL!"),
        (ErrorKind::Div0, "#DIV/0!"),
        (ErrorKind::Value, "#VALUE!"),
        (ErrorKind::Ref, "#REF!"),
        (ErrorKind::Name, "#NAME?"),
        (ErrorKind::Num, "#NUM!"),
        (ErrorKind::Na, "#N/A"),
        (ErrorKind::Spill, "#SPILL!"),
        (ErrorKind::Calc, "#CALC!"),
        (ErrorKind::Circular, "#CIRC!"),
        (ErrorKind::Unsupported, "#UNSUPPORTED!"),
        (ErrorKind::Unreadable, "#ERROR!"),
    ];

    /// The text a cell shows, such as `#DIV/0!`.
    pub fn code(self) -> &'static str {
        Self::ALL.iter().find(|(kind, _)| *kind == self).map_or("#ERROR!", |(_, code)| code)
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.iter().find(|(_, c)| c.eq_ignore_ascii_case(code)).map(|(kind, _)| *kind)
    }
}

impl fmt::Display for ErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

impl Serialize for ErrorKind {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.code())
    }
}

impl<'de> Deserialize<'de> for ErrorKind {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let code = String::deserialize(d)?;
        Self::from_code(&code)
            .ok_or_else(|| D::Error::custom(format!("{code} is not an error value")))
    }
}

/// What a cell shows. In JSON: `null`, a number, a string, a boolean or `{ "error": "#DIV/0!" }`.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Value {
    #[default]
    Blank,
    Number(f64),
    Text(String),
    Bool(bool),
    Error(ErrorKind),
}

/// What a person or a file puts in a cell. In JSON as a [`Value`], or `{ "formula": "=A1*2" }`.
///
/// Nothing is guessed from text: `Text("1/2")` stays text. A date is its serial number in Excel's
/// 1900 system, and a formula is written as in US English Excel.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Input {
    #[default]
    Blank,
    Number(f64),
    Text(String),
    Bool(bool),
    Error(ErrorKind),
    Formula(String),
}

impl Input {
    pub fn formula(text: impl Into<String>) -> Self {
        Input::Formula(text.into())
    }
}

impl From<Value> for Input {
    fn from(value: Value) -> Self {
        match value {
            Value::Blank => Input::Blank,
            Value::Number(n) => Input::Number(n),
            Value::Text(t) => Input::Text(t),
            Value::Bool(b) => Input::Bool(b),
            Value::Error(e) => Input::Error(e),
        }
    }
}

/// The JSON shape of a [`Value`] and an [`Input`].
#[derive(Deserialize)]
#[serde(untagged)]
enum Shape {
    Blank,
    Bool(bool),
    Number(f64),
    Text(String),
    Error { error: ErrorKind },
    Formula { formula: String },
}

impl Serialize for Value {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Value::Blank => s.serialize_unit(),
            Value::Number(n) => s.serialize_f64(*n),
            Value::Text(t) => s.serialize_str(t),
            Value::Bool(b) => s.serialize_bool(*b),
            Value::Error(e) => {
                let mut map = s.serialize_map(Some(1))?;
                map.serialize_entry("error", e.code())?;
                map.end()
            }
        }
    }
}

impl Serialize for Input {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Input::Blank => s.serialize_unit(),
            Input::Number(n) => s.serialize_f64(*n),
            Input::Text(t) => s.serialize_str(t),
            Input::Bool(b) => s.serialize_bool(*b),
            Input::Error(e) => Value::Error(*e).serialize(s),
            Input::Formula(f) => {
                let mut map = s.serialize_map(Some(1))?;
                map.serialize_entry("formula", f)?;
                map.end()
            }
        }
    }
}

impl<'de> Deserialize<'de> for Input {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(match Shape::deserialize(d)? {
            Shape::Blank => Input::Blank,
            Shape::Bool(b) => Input::Bool(b),
            Shape::Number(n) => Input::Number(n),
            Shape::Text(t) => Input::Text(t),
            Shape::Error { error } => Input::Error(error),
            Shape::Formula { formula } => Input::Formula(formula),
        })
    }
}

impl<'de> Deserialize<'de> for Value {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(match Input::deserialize(d)? {
            Input::Blank => Value::Blank,
            Input::Number(n) => Value::Number(n),
            Input::Text(t) => Value::Text(t),
            Input::Bool(b) => Value::Bool(b),
            Input::Error(e) => Value::Error(e),
            Input::Formula(_) => return Err(D::Error::custom("a value cannot be a formula")),
        })
    }
}

/// A whole workbook, as far as calculation is concerned.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Workbook {
    pub sheets: Vec<Sheet>,
    #[serde(default)]
    pub names: Vec<Name>,
    /// Ranges whose values the caller could not read. Every formula that depends on a cell in one shows
    /// [`ErrorKind::Unreadable`]; the cells themselves are not filled in, and [`Calc::failed`] does not
    /// list them. Fixed until the next load: setting a cell inside one does not make it known.
    ///
    /// [`Calc::failed`]: crate::Calc::failed
    #[serde(default)]
    pub unknown: Vec<Range>,
    #[serde(default)]
    pub tables: Vec<Table>,
    /// The IANA time zone `NOW()` and `TODAY()` use, such as `Europe/Paris`. UTC when left out.
    #[serde(default)]
    pub timezone: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Sheet {
    pub name: String,
    /// The non-empty cells as `(row, column, input)`, in any order. The last entry for a cell wins.
    #[serde(default)]
    pub cells: Vec<(u32, u32, Input)>,
    /// The rows a person hid, from 1, in any order. `SUBTOTAL(109,…)` leaves them out, and
    /// `SUBTOTAL(9,…)` does not.
    #[serde(default)]
    pub hidden_rows: Vec<u32>,
    /// The rows a filter hides, from 1, in any order. Every `SUBTOTAL` leaves them out.
    #[serde(default)]
    pub filtered_rows: Vec<u32>,
}

/// A defined name.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Name {
    pub name: String,
    /// What it stands for, with or without a leading `=`: `Inputs!$B$7`, `0.21`, `SUM(Costs!$B:$B)`.
    pub refers_to: String,
    /// The sheet it belongs to, or `None` when the whole workbook can use it.
    #[serde(default)]
    pub sheet: Option<u32>,
}

/// A structured table, for references such as `Sales[Amount]`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Table {
    pub name: String,
    /// The whole table, with its header and totals rows.
    pub range: Range,
    /// The column names, left to right, one for each column of `range`.
    pub columns: Vec<String>,
    #[serde(default = "yes")]
    pub header_row: bool,
    #[serde(default)]
    pub totals_row: bool,
}

fn yes() -> bool {
    true
}

/// A new input for one cell.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Edit {
    pub cell: Cell,
    #[serde(default)]
    pub input: Input,
}

/// A cell whose value moved.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub cell: Cell,
    pub before: Value,
    pub after: Value,
}

/// A formula that cannot be computed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Failed {
    pub cell: Cell,
    /// What the cell holds: [`ErrorKind::Unsupported`] or [`ErrorKind::Unreadable`].
    pub error: ErrorKind,
    /// The functions the engine lacks, and the names and tables used in a way it does not cover.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub uses: Vec<String>,
    pub why: String,
}

/// What a recalculation did.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Recalc {
    /// Every cell whose value differs from the last recalculation, edited cells included, in order.
    pub changed: Vec<Change>,
    /// Every formula in the workbook that cannot be computed, not only new ones.
    pub failed: Vec<Failed>,
}

/// Something a formula reads.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Reference {
    pub range: Range,
    /// The defined name it was reached through, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// What a cell reads directly.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Precedents {
    /// In the order the formula mentions them, each once.
    pub references: Vec<Reference>,
    /// True when the formula also picks cells as it runs (`INDIRECT`, `OFFSET`, `A1:INDEX(…)`), so
    /// `references` may not be everything it reads.
    pub dynamic: bool,
}

/// Something the calculation could not do, as a plain sentence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CalcError(pub String);

impl CalcError {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for CalcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for CalcError {}
