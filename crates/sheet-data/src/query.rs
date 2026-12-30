//! What a sheet asks of a data file, and the answer. Both are plain JSON, since the engine that can
//! read the file and the page that shows the answer are two processes.

use serde::{Deserialize, Serialize};
use sheet_model::ErrorCode;
use sheet_model::files::{DataColumn, DataSource, SourceFile};

use crate::{Grid, Plan};

/// A data file and how to read it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Reads {
    pub source: SourceFile,
    pub columns: Vec<DataColumn>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub empty: Vec<String>,
}

impl From<&DataSource> for Reads {
    fn from(data: &DataSource) -> Self {
        Self {
            source: data.source.clone(),
            columns: data.columns.clone(),
            empty: data.empty.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "ask", rename_all = "camelCase")]
pub enum Query {
    /// The first rows, and how many there are.
    Rows {
        from: Reads,
        most: u32,
    },
    Pivot {
        from: Reads,
        plan: Plan,
    },
}

impl Query {
    pub fn reads(&self) -> &Reads {
        match self {
            Self::Rows { from, .. } | Self::Pivot { from, .. } => from,
        }
    }
}

/// What came of a query: a grid, or why there is none.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Answer {
    /// What was asked. An answer to anything else is an old one.
    pub asked: Query,
    #[serde(flatten)]
    pub got: Got,
    /// What a person should know about the file, such as a value that does not fit its column.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

impl Answer {
    /// The answer when a file broke the code that reads it.
    pub fn problem(asked: &Query, why: String) -> Self {
        let got = Got::Problem { error: ErrorCode::Ref, why };
        Self { asked: asked.clone(), got, notes: Vec::new() }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Got {
    Grid(Grid),
    Problem {
        /// What the block's first cell shows.
        error: ErrorCode,
        why: String,
    },
}
