//! A list of SQL steps, ready to run.
//!
//! This is the whole agreement between whoever has steps and whoever runs
//! them. It knows nothing about where the steps come from, and a single query is a plan with
//! one step. `docs/step-run.md` says what each side promises.

use serde::{Deserialize, Serialize};

/// The version this crate reads and writes. A runner refuses any other.
pub const VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plan {
    pub version: u32,
    #[serde(default)]
    pub settings: Vec<Setting>,
    /// In run order: a step only needs steps that come before it.
    pub steps: Vec<Step>,
}

/// A value the steps read with `getvariable('name')`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Setting {
    pub name: String,
    /// A SQL expression, such as `'2026-10'` or `date '2026-10-01'`.
    pub sql: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    /// The plain name, without quotes. Unique when case is ignored.
    pub name: String,
    /// One query, byte for byte as it was written, with no closing semicolon.
    pub sql: String,
    /// Names of the earlier steps this query reads.
    #[serde(default)]
    pub needs: Vec<String>,
    /// Files this query reads, as written, relative to the project folder.
    /// May hold patterns such as `sales/*.csv`.
    #[serde(default)]
    pub reads: Vec<String>,
    /// True when a file path is worked out in a way that could not be followed,
    /// so `reads` may be missing something.
    #[serde(default, skip_serializing_if = "is_false")]
    pub reads_unclear: bool,
    /// Names of the settings this query uses.
    #[serde(default)]
    pub settings: Vec<String>,
    /// Any row this query returns is a failure, and nothing is handed over.
    #[serde(default, skip_serializing_if = "is_false")]
    pub must_be_empty: bool,
    /// This step's rows are a result to hand over.
    #[serde(default, skip_serializing_if = "is_false")]
    pub result: bool,
    /// A file that the rows of a result are saved to as well, from the project folder, with settings in
    /// braces: `reports/net-{month}.xlsx`. It ends in `.xlsx`, `.csv` or `.parquet`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub save: Option<String>,
}

fn is_false(b: &bool) -> bool {
    !*b
}

impl Plan {
    /// A plan for one query.
    pub fn single(name: &str, sql: &str) -> Plan {
        let step = Step { name: name.into(), sql: sql.into(), result: true, ..Step::default() };
        Plan { version: VERSION, settings: vec![], steps: vec![step] }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn goes_through_json_unchanged() {
        let mut plan = Plan::single("loans", "select 'a;b' as \"x\"\r\n-- end");
        plan.settings.push(Setting { name: "month".into(), sql: "'2026-10'".into() });
        let json = serde_json::to_string(&plan).unwrap();
        assert_eq!(serde_json::from_str::<Plan>(&json).unwrap(), plan);
    }
}
