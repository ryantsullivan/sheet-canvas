//! Which functions a formula calls, and the list of every function Excel has.

use std::collections::BTreeSet;

/// The functions a formula calls, without Excel's `_xlfn.` style prefixes.
pub fn used(formula: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut word = String::new();
    let mut quote = None;
    for c in formula.chars() {
        if let Some(q) = quote {
            if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            '"' | '\'' => {
                quote = Some(c);
                word.clear();
            }
            '(' => {
                let name = word.to_uppercase();
                let name = name.trim_start_matches("_XLFN.").trim_start_matches("_XLWS.");
                if name.starts_with(|c: char| c.is_ascii_alphabetic()) {
                    found.insert(name.to_string());
                }
                word.clear();
            }
            c if c.is_alphanumeric() || c == '_' || c == '.' => word.push(c),
            _ => word.clear(),
        }
    }
    found
}

pub struct Function {
    pub name: &'static str,
    pub group: &'static str,
    /// In the plan's scope: what finance models and dashboards use.
    pub in_scope: bool,
}

/// Every worksheet function in Excel, from `functions.tsv`.
pub fn all() -> Vec<Function> {
    let lines = include_str!("../functions.tsv").lines();
    lines
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| {
            let mut fields = line.split('\t');
            Function {
                group: fields.next().unwrap_or_default(),
                name: fields.next().unwrap_or_default(),
                in_scope: fields.next() == Some("scope"),
            }
        })
        .collect()
}
