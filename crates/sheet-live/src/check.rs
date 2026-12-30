//! The audit of an open workbook for the page: each finding with its cells, to mark them on the sheet.

use serde::Serialize;
use sheet_kit::Severity;
use sheet_model::calc::CellRef;
use sheet_trace::Scope;

use crate::explain;
use crate::page::Rect;
use crate::session::Session;

/// The most findings that are listed, and the most places of one.
const MOST: usize = 500;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Checked {
    /// The most serious first, and then in reading order.
    pub findings: Vec<Found>,
    /// How many more there are than are listed.
    #[serde(skip_serializing_if = "is_zero")]
    pub more: usize,
    /// Why the values are not calculated. The findings then rest on none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not_calculated: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Found {
    pub rule: &'static str,
    pub severity: Severity,
    pub message: String,
    /// What the calculation said of an error.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub formula: Option<String>,
    pub places: Vec<Place>,
    #[serde(skip_serializing_if = "is_zero")]
    pub more: usize,
}

/// Cells by the id of their sheet, and as a person reads them.
#[derive(Debug, Serialize)]
pub struct Place {
    pub sheet: String,
    pub range: Rect,
    pub address: String,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// Checks the whole workbook by the rules of its kit.
pub fn check(session: &Session) -> Checked {
    let all = sheet_trace::audit(&explain::model(session), Scope::default());
    let more = all.len().saturating_sub(MOST);
    let findings = all.into_iter().take(MOST).map(|finding| {
        let places = finding.ranges.iter().take(MOST).filter_map(|at| {
            let sheet = session.sheet_at(at.sheet)?;
            Some(Place {
                sheet: sheet.to_string(),
                range: Rect::of(at.range),
                address: session.address(sheet, at.range),
            })
        });
        let first = finding.ranges.first().filter(|_| finding.rule == "formula-error");
        let detail = first.and_then(|at| {
            session.failed().get(&CellRef { sheet: at.sheet, cell: at.range.start }).cloned()
        });
        Found {
            rule: finding.rule,
            severity: finding.severity,
            detail,
            places: places.collect(),
            more: finding.ranges.len().saturating_sub(MOST),
            formula: finding.formula,
            message: finding.message,
        }
    });
    Checked {
        findings: findings.collect(),
        more,
        not_calculated: session.calc_problem().map(str::to_string),
    }
}
