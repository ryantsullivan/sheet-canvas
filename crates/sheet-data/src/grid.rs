//! What a linked source or a pivot puts on a sheet: one header row and rows of values.

use serde::{Deserialize, Serialize};
use sheet_model::CellValue;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Grid {
    /// The name of each column, all different, whatever the case.
    pub columns: Vec<String>,
    /// The number format of each column, by its name.
    pub formats: Vec<Option<String>>,
    /// The columns at the start that say what a row is about.
    pub labels: usize,
    pub rows: Vec<Vec<CellValue>>,
    /// Whether the last row is for everything together.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub totals: bool,
    /// The rows there are, when these are only the first of them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cut_from: Option<u64>,
}

/// Gives each name that an earlier one has, whatever the case, a number of its own.
pub fn distinct(names: Vec<String>) -> Vec<String> {
    let mut taken = std::collections::HashSet::new();
    let given: std::collections::HashSet<String> = names.iter().map(|n| n.to_lowercase()).collect();
    names
        .into_iter()
        .map(|name| {
            let name = if name.trim().is_empty() { "Column".to_string() } else { name };
            if taken.insert(name.to_lowercase()) {
                return name;
            }
            let numbered = (2..).map(|n| format!("{name} {n}"));
            let free = |n: &String| {
                let lower = n.to_lowercase();
                !given.contains(&lower) && taken.insert(lower)
            };
            numbered
                .into_iter()
                .find({
                    let mut free = free;
                    move |n| free(n)
                })
                .expect("numbers never run out")
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_columns_are_all_different() {
        let names = ["Rides", "rides", "", "Rides 2", "RIDES"].map(str::to_string).to_vec();
        assert_eq!(distinct(names), ["Rides", "rides 3", "Column", "Rides 2", "RIDES 4"]);
    }
}
