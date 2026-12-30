//! What a cell shows once it is calculated.

use std::fmt;

use serde::{Deserialize, Serialize};

/// A calculated value. In JSON it is `null`, a number, a string, a boolean or
/// `{"error": "#N/A"}`. Dates are numbers, counted in days as Excel does (the 1900 system); the
/// cell's number format makes them read as dates.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum CellValue {
    #[default]
    Blank,
    /// Build it with [`CellValue::number`]. JSON has no infinity, so one that slips through is
    /// written as `#NUM!` rather than `null`, which would read as a blank cell.
    Number(#[serde(serialize_with = "finite_or_error")] f64),
    Bool(bool),
    Text(String),
    Error {
        error: ErrorCode,
    },
}

pub(crate) fn finite_or_error<S: serde::Serializer>(n: &f64, out: S) -> Result<S::Ok, S::Error> {
    if n.is_finite() {
        out.serialize_f64(*n)
    } else {
        CellValue::error(ErrorCode::Num).serialize(out)
    }
}

impl CellValue {
    /// A number, or `#NUM!` when a calculation went past what a number can hold.
    pub fn number(n: f64) -> Self {
        if n.is_finite() { Self::Number(n) } else { Self::error(ErrorCode::Num) }
    }

    pub const fn error(error: ErrorCode) -> Self {
        Self::Error { error }
    }
}

/// The errors a cell can hold. The last three are ours: Excel has no value for them, and a
/// wrong number must never stand in for one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ErrorCode {
    #[serde(rename = "#NULL!")]
    Null,
    #[serde(rename = "#DIV/0!")]
    Div0,
    #[serde(rename = "#VALUE!")]
    Value,
    #[serde(rename = "#REF!")]
    Ref,
    #[serde(rename = "#NAME?")]
    Name,
    #[serde(rename = "#NUM!")]
    Num,
    #[serde(rename = "#N/A")]
    NotAvailable,
    #[serde(rename = "#SPILL!")]
    Spill,
    #[serde(rename = "#CALC!")]
    Calc,
    #[serde(rename = "#FIELD!")]
    Field,
    #[serde(rename = "#BLOCKED!")]
    Blocked,
    #[serde(rename = "#CONNECT!")]
    Connect,
    #[serde(rename = "#EXTERNAL!")]
    External,
    #[serde(rename = "#BUSY!")]
    Busy,
    #[serde(rename = "#GETTING_DATA")]
    GettingData,
    #[serde(rename = "#PYTHON!")]
    Python,
    #[serde(rename = "#TIMEOUT!")]
    Timeout,
    #[serde(rename = "#UNKNOWN!")]
    Unknown,
    /// The cell depends on itself.
    #[serde(rename = "#CIRC!")]
    Circular,
    /// The formula uses something the calculation engine cannot do.
    #[serde(rename = "#UNSUPPORTED!")]
    Unsupported,
    /// The formula cannot be read, such as one with a bracket missing.
    #[serde(rename = "#ERROR!")]
    Unreadable,
}

impl ErrorCode {
    pub const ALL: [Self; 21] = [
        Self::Null,
        Self::Div0,
        Self::Value,
        Self::Ref,
        Self::Name,
        Self::Num,
        Self::NotAvailable,
        Self::Spill,
        Self::Calc,
        Self::Field,
        Self::Blocked,
        Self::Connect,
        Self::External,
        Self::Busy,
        Self::GettingData,
        Self::Python,
        Self::Timeout,
        Self::Unknown,
        Self::Circular,
        Self::Unsupported,
        Self::Unreadable,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Null => "#NULL!",
            Self::Div0 => "#DIV/0!",
            Self::Value => "#VALUE!",
            Self::Ref => "#REF!",
            Self::Name => "#NAME?",
            Self::Num => "#NUM!",
            Self::NotAvailable => "#N/A",
            Self::Spill => "#SPILL!",
            Self::Calc => "#CALC!",
            Self::Field => "#FIELD!",
            Self::Blocked => "#BLOCKED!",
            Self::Connect => "#CONNECT!",
            Self::External => "#EXTERNAL!",
            Self::Busy => "#BUSY!",
            Self::GettingData => "#GETTING_DATA",
            Self::Python => "#PYTHON!",
            Self::Timeout => "#TIMEOUT!",
            Self::Unknown => "#UNKNOWN!",
            Self::Circular => "#CIRC!",
            Self::Unsupported => "#UNSUPPORTED!",
            Self::Unreadable => "#ERROR!",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|e| e.as_str() == text)
    }
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_plain_json() {
        let values = vec![
            CellValue::Blank,
            CellValue::Number(41.5),
            CellValue::Bool(true),
            CellValue::Text("Rides".into()),
            CellValue::error(ErrorCode::NotAvailable),
        ];
        let json = serde_json::to_string(&values).unwrap();
        assert_eq!(json, r##"[null,41.5,true,"Rides",{"error":"#N/A"}]"##);
        assert_eq!(serde_json::from_str::<Vec<CellValue>>(&json).unwrap(), values);
    }

    #[test]
    fn a_number_out_of_range_is_an_error_and_never_blank() {
        assert_eq!(CellValue::number(f64::NAN), CellValue::error(ErrorCode::Num));
        let json = serde_json::to_string(&CellValue::Number(f64::INFINITY)).unwrap();
        assert_eq!(json, r##"{"error":"#NUM!"}"##);
    }

    #[test]
    fn the_schema_lists_the_same_errors() {
        let schema: serde_json::Value =
            serde_json::from_str(include_str!("../../../schemas/common.schema.json")).unwrap();
        let listed = &schema["$defs"]["error"]["enum"];
        assert_eq!(*listed, serde_json::to_value(ErrorCode::ALL).unwrap());
    }

    #[test]
    fn error_names_agree_with_their_json() {
        for error in ErrorCode::ALL {
            assert_eq!(serde_json::to_value(error).unwrap(), error.as_str());
            assert_eq!(ErrorCode::parse(error.as_str()), Some(error));
        }
    }
}
