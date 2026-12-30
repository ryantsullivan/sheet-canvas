//! The rules a workbook is checked by. `docs/KITS.md` lists them, and a brand kit says how serious each
//! one is. Every finding names its cells and says what is wrong and what would put it right.

mod formulas;
mod inputs;
mod loops;
mod patterns;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use serde::Serialize;
use sheet_kit::Severity;
use sheet_model::calc::{CellRef, RangeRef};
use sheet_model::cells::Content;
use sheet_model::files::{
    Comparison, ConditionalRule, Dashboard, Operand, SeriesName, TileKind, ValidationRule,
};
use sheet_model::formula::shift;
use sheet_model::{CellPos, CellRange, CellValue, ErrorCode, MAX_COLS, MAX_ROWS, Role};

use crate::cause;
use crate::model::{Filled, Model, plain, reach, rectangles};
use crate::parse::{Kind, parse};

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Finding {
    /// One of [`sheet_kit::RULES`].
    pub rule: &'static str,
    pub severity: Severity,
    pub address: String,
    /// More places with the same problem.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub also: Vec<String>,
    /// All of them, that of `address` first.
    #[serde(skip)]
    pub ranges: Vec<RangeRef>,
    /// The formula of the first cell.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub formula: Option<String>,
    pub message: String,
}

/// What to check. Everything, unless it is narrowed.
#[derive(Clone, Copy, Debug, Default)]
pub struct Scope<'a> {
    /// Only findings on these cells.
    pub range: Option<RangeRef>,
    /// Only these rules.
    pub rules: Option<&'a [String]>,
}

/// Checks a workbook and gives the findings, the most serious first and then in reading order.
pub fn audit(model: &Model, scope: Scope) -> Vec<Finding> {
    let mut audit = Audit::new(model, scope);
    let overwritten = audit.broken_patterns();
    audit.loops();
    audit.failed_checks();
    audit.formula_errors();
    audit.formulas();
    audit.numbers_as_text();
    audit.inputs(&overwritten);
    audit.direct_formatting();
    audit.charts();
    let mut findings = audit.findings;
    findings.retain(|f| {
        let overlaps =
            |only: RangeRef, r: &RangeRef| only.sheet == r.sheet && only.range.overlaps(&r.range);
        scope.range.is_none_or(|only| f.ranges.iter().any(|range| overlaps(only, range)))
    });
    findings.sort_by_key(|f| {
        (std::cmp::Reverse(f.severity), f.ranges[0].sheet, f.ranges[0].range.start, f.rule)
    });
    findings
}

/// A value where the cells around it have a formula.
#[derive(Clone, Debug, PartialEq)]
pub struct TypedOver {
    pub at: CellRef,
    /// A cell with the formula.
    pub from: CellRef,
    /// The formula it would have, filled from there.
    pub formula: String,
}

/// The values that stand where a formula was, or should be, in reading order. Those of a workbook whose
/// kit turns the rule off are not looked for.
pub fn typed_over(model: &Model) -> Vec<TypedOver> {
    let only = ["broken-pattern".to_string()];
    let audit = Audit::new(model, Scope { rules: Some(&only), range: None });
    if !audit.runs("broken-pattern") {
        return Vec::new();
    }
    let is_value = |at: &CellRef| {
        let content = model.line(*at).map(|line| &line.content);
        !matches!(content, None | Some(Content::Blank | Content::Formula(_)))
    };
    let found = audit.out_of_line().into_iter().filter(|(at, _)| is_value(at));
    found.map(|(at, from)| TypedOver { at, from, formula: audit.filled_from(from, at) }).collect()
}

struct Audit<'a, 'b> {
    model: &'a Model<'b>,
    severity: HashMap<&'static str, Severity>,
    /// Each formula as it reads from its own cell, so filled ones are equal.
    patterns: BTreeMap<CellRef, Arc<str>>,
    findings: Vec<Finding>,
}

impl<'a, 'b> Audit<'a, 'b> {
    fn new(model: &'a Model<'b>, scope: Scope) -> Self {
        let wanted = |rule: &str| scope.rules.is_none_or(|only| only.iter().any(|r| r == rule));
        let severity = sheet_kit::RULES
            .into_iter()
            .filter(|rule| wanted(rule))
            .map(|rule| (rule, model.kit.rules.get(rule).copied().unwrap_or(Severity::Warning)));
        let mut known: HashMap<String, Arc<str>> = HashMap::new();
        let mut pattern = |at: CellRef, text: &str| {
            let pattern = match parse(text) {
                Ok(expr) => expr.pattern(at.cell),
                Err(_) => text.to_string(),
            };
            known.entry(pattern).or_insert_with_key(|p| p.as_str().into()).clone()
        };
        let formulas = model.graph.formulas();
        Self {
            model,
            severity: severity.filter(|(_, severity)| *severity != Severity::Off).collect(),
            patterns: formulas.map(|(at, f)| (at, pattern(at, &f.text))).collect(),
            findings: Vec::new(),
        }
    }

    fn runs(&self, rule: &str) -> bool {
        self.severity.contains_key(rule)
    }

    fn add(&mut self, rule: &'static str, range: RangeRef, message: String) {
        self.add_all(rule, vec![range], message);
    }

    /// Adds one finding for several places.
    fn add_all(&mut self, rule: &'static str, ranges: Vec<RangeRef>, message: String) {
        let Some(&severity) = self.severity.get(rule) else { return };
        let first = CellRef { sheet: ranges[0].sheet, cell: ranges[0].range.start };
        let mut addresses = ranges.iter().map(|range| self.model.graph.address(*range));
        self.findings.push(Finding {
            rule,
            severity,
            address: addresses.next().unwrap_or_default(),
            also: addresses.collect(),
            formula: self.model.graph.formula(first).map(|f| f.text.clone()),
            ranges,
            message,
        });
    }

    /// Adds a finding for each group of cells beside each other whose key is the same. `message` is
    /// given the group and what was kept for its first cell.
    fn add_groups<T>(
        &mut self,
        rule: &'static str,
        hits: Vec<(CellRef, String, T)>,
        message: impl Fn(&Model, RangeRef, &T) -> String,
    ) {
        let ranges = rectangles(hits.iter().map(|(at, key, _)| (*at, key.clone())));
        let kept: HashMap<CellRef, T> = hits.into_iter().map(|(at, _, kept)| (at, kept)).collect();
        for range in ranges {
            let first = CellRef { sheet: range.sheet, cell: range.range.start };
            let text = message(self.model, range, &kept[&first]);
            self.add(rule, range, text);
        }
    }

    fn pattern(&self, at: CellRef) -> String {
        self.patterns.get(&at).map(|p| p.to_string()).unwrap_or_default()
    }

    fn failed_checks(&mut self) {
        let rule = "failed-check";
        if !self.runs(rule) {
            return;
        }
        let failed = self.model.lines().filter_map(|(at, line)| {
            if line.role != Some(Role::Check) {
                return None;
            }
            let value = self.model.value(at);
            line.fails(&value).then(|| (at, format!("{value:?} {}", self.pattern(at)), value))
        });
        let failed: Vec<_> = failed.collect();
        self.add_groups(rule, failed, |model, range, value| {
            let first = CellRef { sheet: range.sheet, cell: range.range.start };
            let what = match model.label(first) {
                Some(label) => format!("The check \"{label}\""),
                None => "This check".into(),
            };
            match value {
                CellValue::Bool(_) => format!("{what} is FALSE."),
                CellValue::Error { error } => {
                    let from = cause::origin(model, first);
                    let from = if from == first {
                        String::new()
                    } else {
                        format!(" in {}", model.graph.cell_address(from))
                    };
                    format!("{what} shows {error}{from}, so it checks nothing.")
                }
                value => format!("{what} shows {} where a check is TRUE or FALSE.", plain(value)),
            }
        });
    }

    fn formula_errors(&mut self) {
        let rule = "formula-error";
        if !self.runs(rule) {
            return;
        }
        let model = self.model;
        let mut hits = Vec::new();
        // An error typed on purpose, such as a gap in a chart.
        let is_meant = |at: CellRef| match model.line(at).map(|line| &line.content) {
            Some(Content::Error(code)) => *code == ErrorCode::NotAvailable,
            Some(Content::Formula(text)) => {
                parse(text).is_ok_and(|e| matches!(e.kind, Kind::Call { name, .. } if name == "NA"))
            }
            _ => false,
        };
        for sheet in 0..model.graph.sheets().len() as u32 {
            let all = CellRange::new(CellPos::new(1, 1), CellPos::new(MAX_ROWS, MAX_COLS));
            for (at, error) in model.errors(RangeRef { sheet, range: all }) {
                // A pivot over cells with an error passes theirs on.
                let from_cells = |filled: &Filled| {
                    (filled.problem.is_none() || filled.cut)
                        && filled.reads.iter().any(|read| model.errors(*read).next().is_some())
                };
                if model.result(at).is_some_and(from_cells) {
                    continue;
                }
                let from = cause::passed_on(model, at);
                // A formula that reads a gap shows an error nobody meant.
                let gap = from.filter(|from| is_meant(*from));
                if from.is_some() && gap.is_none()
                    || is_meant(at)
                    || error == ErrorCode::Circular
                    || model.role(at) == Some(Role::Check)
                {
                    continue;
                }
                hits.push((at, format!("{error} {gap:?} {}", self.pattern(at)), (error, gap)));
            }
        }
        self.add_groups(rule, hits, |model, range, (error, gap)| {
            let first = CellRef { sheet: range.sheet, cell: range.range.start };
            let cells = range.range.cells().map(|cell| CellRef { sheet: range.sheet, cell });
            let from: Vec<CellRef> = cells.take(10_000).collect();
            let (reached, _) = reach(&from, 10_000, |cell, next| {
                let readers = model.graph.readers(crate::graph::whole(cell));
                readers.into_iter().filter(|r| cause::error(model, *r).is_some()).for_each(next);
            });
            let spread = match reached.len() - from.len() {
                0 => String::new(),
                1 => " One more cell shows an error because of it.".into(),
                n => format!(" {n} more cells show an error because of it."),
            };
            let why = match gap {
                Some(gap) => {
                    let gap = model.graph.cell_address(*gap);
                    format!("It reads {gap}, where {error} stands on purpose.")
                }
                None => cause::why(model, first),
            };
            format!("It shows {error}. {why}{spread}")
        });
    }

    fn direct_formatting(&mut self) {
        let rule = "direct-formatting";
        if !self.runs(rule) {
            return;
        }
        let mut styled: BTreeMap<(u32, &str), Vec<(CellRef, String)>> = BTreeMap::new();
        for (at, line) in self.model.lines() {
            if let Some(style) = &line.style {
                styled.entry((at.sheet, style)).or_default().push((at, String::new()));
            }
        }
        for ((_, style), cells) in styled {
            let message = format!(
                "The style \"{style}\" is set by hand, so it stays as it is when the brand kit changes. A cell style such as Input or Total changes with the kit."
            );
            self.add_all(rule, rectangles(cells), message);
        }
    }

    fn charts(&mut self) {
        let most = usize::from(self.model.kit.charts.max_series);
        for (id, chart) in &self.model.book.charts {
            if chart.series.len() <= most {
                continue;
            }
            let order = self.model.book.sheet_order();
            // A chart that only a dashboard shows is found where the dashboard is.
            let shown = |(_, board): &(&String, &Dashboard)| {
                let tiles = board.tiles.iter().filter_map(|tile| tile.known());
                tiles
                    .into_iter()
                    .any(|t| matches!(&t.kind, TileKind::Chart { chart } if chart == id))
            };
            let home = match &chart.place {
                Some(place) => Some(place.sheet.as_str()),
                None => self.model.book.dashboards.iter().find(shown).map(|(id, _)| id.as_str()),
            };
            let Some(sheet) = order.iter().position(|id| Some(*id) == home) else {
                continue;
            };
            let title = chart.title.as_deref().map(|t| format!(" \"{t}\"")).unwrap_or_default();
            let message = format!(
                "The chart{title} has {} series, and more than {most} are hard to tell apart. Split it, or show fewer.",
                chart.series.len()
            );
            let at = chart.place.as_ref().map_or(CellPos::new(1, 1), |place| place.cell);
            let range = RangeRef { sheet: sheet as u32, range: CellRange::cell(at) };
            self.add("too-many-series", range, message);
        }
    }

    /// Every range that something other than a cell's formula shows or uses: charts, pivots, published
    /// ranges, watched outputs, and the rules for what cells accept and how they look.
    fn shown_elsewhere(&self) -> Vec<RangeRef> {
        let book = self.model.book;
        let mut texts: BTreeSet<&str> = BTreeSet::new();
        for chart in book.charts.values() {
            texts.extend(chart.categories.as_deref());
            for series in &chart.series {
                texts.insert(&series.values);
                texts.extend(series.x.as_deref());
                if let Some(SeriesName::Cell { range, .. }) = &series.name {
                    texts.insert(range);
                }
            }
        }
        texts.extend(book.dashboards.values().flat_map(Dashboard::ranges));
        for pivot in book.pivots.values() {
            texts.insert(&pivot.source);
            texts.extend(pivot.reads());
        }
        texts.extend(book.published.values().map(|range| range.source.range.as_str()));
        let mut found = self.model.watched();
        found.extend(texts.into_iter().filter_map(|text| self.model.locate(text, None)));
        for (sheet, id) in (0..).zip(book.sheet_order()) {
            let settings = &book.sheets[id].settings;
            for item in settings.validation.iter().filter_map(|item| item.known()) {
                match &item.rule {
                    ValidationRule::List { source, .. } => {
                        let source = source.as_deref();
                        found.extend(source.and_then(|text| self.model.locate(text, Some(sheet))));
                    }
                    ValidationRule::Checkbox {} => {}
                    ValidationRule::Integer(when)
                    | ValidationRule::Decimal(when)
                    | ValidationRule::Date(when)
                    | ValidationRule::TextLength(when) => {
                        self.compared(when, sheet, item.range, &mut found);
                    }
                    ValidationRule::Formula { formula } => {
                        self.read_by_rule(formula, sheet, item.range, &mut found);
                    }
                }
            }
            for item in settings.conditional.iter().filter_map(|item| item.known()) {
                match &item.rule {
                    ConditionalRule::Cell { when, .. } => {
                        self.compared(when, sheet, item.range, &mut found);
                    }
                    ConditionalRule::Formula { formula, .. } => {
                        self.read_by_rule(formula, sheet, item.range, &mut found);
                    }
                    _ => {}
                }
            }
        }
        found
    }

    fn compared(&self, when: &Comparison, sheet: u32, on: CellRange, found: &mut Vec<RangeRef>) {
        for operand in [Some(&when.value), when.to.as_ref()].into_iter().flatten() {
            if let Operand::Text(text) = operand
                && text.starts_with('=')
            {
                self.read_by_rule(text, sheet, on, found);
            }
        }
    }

    /// What the formula of a rule reads. It is written for the first cell of the range it is on, and
    /// moves along like a filled one.
    fn read_by_rule(&self, text: &str, sheet: u32, on: CellRange, found: &mut Vec<RangeRef>) {
        let ranges = |text: &str, cell| {
            let mut ranges = Vec::new();
            if let Ok(expr) = parse(text) {
                let at = CellRef { sheet, cell };
                expr.each(&mut |part| ranges.push(self.model.graph.range(part, at)));
            }
            ranges
        };
        let moved = shift(text, i64::from(on.rows()) - 1, i64::from(on.cols()) - 1);
        // Both have the same parts in the same order.
        for (first, last) in ranges(text, on.start).into_iter().zip(ranges(&moved, on.end)) {
            let Some(first) = first else { continue };
            let end = last.map_or(first.range.end, |last| last.range.end);
            let range = CellRange::new(first.range.start, end);
            found.push(RangeRef { sheet: first.sheet, range });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{bike_share, book, model};
    use sheet_model::cells::Fill;

    /// The findings of a workbook, as `rule address`.
    fn found(book: &sheet_model::book::Book) -> Vec<String> {
        list(&audit(&model(book), Scope::default()))
    }

    fn list(findings: &[Finding]) -> Vec<String> {
        findings.iter().map(|f| format!("{} {}", f.rule, f.address)).collect()
    }

    /// Only the findings of one rule, by address.
    fn of(rule: &str, sheets: &[(&str, &str)], names: &[(&str, &str)]) -> Vec<(String, String)> {
        let book = book(sheets, names);
        let rules = [rule.to_string()];
        let found = audit(&model(&book), Scope { rules: Some(&rules), range: None });
        found.into_iter().map(|f| (f.address, f.message)).collect()
    }

    fn addresses(found: &[(String, String)]) -> Vec<&str> {
        found.iter().map(|(address, _)| address.as_str()).collect()
    }

    #[test]
    fn a_period_without_an_end_is_not_a_typed_figure() {
        let sheets = [("Plan", "B1   =IF(A1=\"\",DATE(9999,12,31),A1+1)\nB2   =DATE(2027,1,1)\n")];
        assert_eq!(addresses(&of("hard-coded-number", &sheets, &[])), ["Plan!B2"]);
    }

    #[test]
    fn the_example_has_only_what_it_should() {
        let expected = [
            "input-without-source Stations!B2:C5",
            "hard-coded-number Summary!B4",
            "direct-formatting Summary!B2",
        ];
        assert_eq!(found(&bike_share()), expected);
    }

    #[test]
    fn a_value_or_a_formula_out_of_line_is_found() {
        let rows = "A1   \"Year\"\nB1   1\nC1   2\nD1   3\nE1   4\nF1   5\n\
            A2   \"Typed over\"\nB2   =B1*2\nC2   =C1*2\nD2   7\nE2   =E1*2\nF2   =F1*2\n\
            A3   \"Other formula\"\nB3   =B1*3\nC3   =C1*3\nD3   =C1*3\nE3   =E1*3\nF3   =F1*3\n\
            A4   \"Last typed\"\nB4   =B1*4\nC4   =C1*4\nD4   =D1*4\nE4   =E1*4\nF4   9\n\
            A5   \"Last reads another row\"\nB5   =B1*5\nC5   =C1*5\nD5   =D1*5\nE5   =E1*5\nF5   =F2*5\n\
            A6   \"First from elsewhere\"\nB6   9\nC6   =B6+C1\nD6   =C6+D1\nE6   =D6+E1\nF6   =E6+F1\n\
            A7   \"Total at the end\"\nB7   =B1+B2\nC7   =C1+C2\nD7   =D1+D2\nE7   =E1+E2\nF7   =SUM(B7:E7)";
        let found = of("broken-pattern", &[("Plan", rows)], &[]);
        assert_eq!(addresses(&found), ["Plan!D2", "Plan!D3", "Plan!F4", "Plan!F5"]);
        assert_eq!(
            found[0].1,
            "It holds the value 7 among cells with a formula. Filled from Plan!C2, it would be =D1*2."
        );
        assert!(found[1].1.starts_with("It uses another formula than the cells beside it."));
    }

    #[test]
    fn a_fill_run_shows_what_was_changed_inside_it() {
        let rows = "B1   1\nC1   2\nD1   3\nE1   4\nB2   =B1*2  fill:B2:E2\nC2   blank\nE2   5\n\
            B3   =B1*3  fill:B3:E3\nD3   =D1*3";
        let found = of("broken-pattern", &[("Plan", rows)], &[]);
        assert_eq!(addresses(&found), ["Plan!C2", "Plan!E2"]);
        assert!(found[0].1.starts_with("It is empty between cells with a formula."));
    }

    #[test]
    fn a_value_typed_over_a_formula_knows_what_it_was() {
        let rows = "B1   1\nC1   2\nD1   3\nE1   4\nB2   =B1*2  fill:B2:E2\nC2   blank\nD2   7\nE2   =E1*9";
        let book = book(&[("Plan", rows)], &[]);
        let found = typed_over(&model(&book));
        let found: Vec<_> = found.iter().map(|f| (f.at.cell.to_string(), &f.formula[..])).collect();
        assert_eq!(found, [("D2".to_string(), "=D1*2")]);
    }

    #[test]
    fn subtotals_and_columns_of_their_own_are_in_line() {
        let rows = "B1   1\nC1   2\nB2   3\nC2   4\nB3   5\nC3   6\n\
            D1   =B1*C1\nE1   =D1/B1\nF1   =E1*C1\nD2   =B2*C2\nE2   =D2/B2\nF2   =E2*C2\n\
            H1   =B1+1\nH2   =B2+1\nH3   =SUM(H1:H2)\nH4   =B4+1\nH5   =B5+1";
        assert_eq!(of("broken-pattern", &[("Plan", rows)], &[]), []);
    }

    #[test]
    fn loops_are_told_once_with_their_cells() {
        let rows = "A1   =B1+1\nB1   =C1\nC1   =A1\nD1   =C1*2\nE1   =E1+1\nF1   =ROWS(F$1:F1)";
        let found = of("circular-reference", &[("Plan", rows)], &[]);
        assert_eq!(addresses(&found), ["Plan!A1", "Plan!E1"]);
        assert!(
            found[0].1.contains("Plan!A1 reads Plan!B1 reads Plan!C1 reads Plan!A1."),
            "{found:?}"
        );
        assert!(found[1].1.contains("Plan!E1 reads Plan!E1."));
    }

    #[test]
    fn errors_are_told_where_they_begin() {
        let rows = "A1   0\nB1   =5/A1\nC1   =B1+1\nD1   =C1+1\nE1   =NA()\nF1   #N/A\nG1   =1+\n\
            A2   =B1=1  @check\nB2   =A1=1  @check\nC2   =A1=0  @check";
        let book = book(&[("Plan", rows)], &[]);
        let findings = audit(&model(&book), Scope::default());
        let errors: Vec<_> = findings.iter().filter(|f| f.severity == Severity::Error).collect();
        let list: Vec<_> = errors.iter().map(|f| format!("{} {}", f.rule, f.address)).collect();
        assert_eq!(
            list,
            [
                "formula-error Plan!B1",
                "formula-error Plan!G1",
                "failed-check Plan!A2",
                "failed-check Plan!B2"
            ]
        );
        assert_eq!(
            errors[0].message,
            "It shows #DIV/0!. It divides by Plan!A1, which is 0. 3 more cells show an error because of it."
        );
        assert!(errors[2].message.contains("#DIV/0! in Plan!B1"));
    }

    #[test]
    fn empty_cells_and_text_in_sums() {
        let rows = "A1   5\nB1   =A1+A9\nC1   =IF(A9=\"\",0,A9)\nD1   =SUM(J1:J9)\nE1   =SUM(A1:A9)\n\
            A3   \"12\"\nA4   \"n/a\"\nF1   =A3*2";
        let sheets = [("Plan", rows)];
        let empty = of("empty-reference", &sheets, &[]);
        assert_eq!(addresses(&empty), ["Plan!B1", "Plan!D1"]);
        assert_eq!(empty[0].1, "It reads Plan!A9, which is empty.");
        let text = of("text-reference", &sheets, &[]);
        assert_eq!(addresses(&text), ["Plan!F1", "Plan!A3"]);
        assert!(text[1].1.contains("so Plan!E1 leaves it out"));
    }

    #[test]
    fn a_total_that_leaves_out_the_last_of_its_list() {
        let rows = "A2   1\nA3   2\nA4   3\nA5   =SUM(A2:A3)\nB2   1\nB3   2\nB4   =SUM(B2:B3)\nB5   4\n\
            B6   =SUM(B2:B3)\nC2   1\nC3   2\nC4   3\nC5   =SUM(C2:C3)+C4\nD8   1\nE8   2\nF8   =D8*2\nG8   =SUM(D8:E8)";
        let found = of("short-total", &[("Plan", rows)], &[]);
        assert_eq!(addresses(&found), ["Plan!A5", "Plan!G8"]);
        assert!(found[0].1.starts_with("It leaves out Plan!A4,"));
    }

    #[test]
    fn units_that_do_not_mix() {
        let rows = "A1   5  fmt:currency0\nA2   0.1  fmt:percent0\nA3   2027-01-01\nA4   7  fmt:integer\n\
            B1   =A1+A2\nB2   =A1*(1+A2)\nB3   =A3+A4\nB4   =A1+A4\nB5   =SUM(A1:A3)\nB6   =A1>A2\nB7   =A3-A3";
        let found = of("mixed-units", &[("Plan", rows)], &[]);
        assert_eq!(addresses(&found), ["Plan!B1", "Plan!B5", "Plan!B6"]);
        assert!(found[0].1.starts_with("It adds or compares an amount in $ and a percentage."));
    }

    #[test]
    fn inputs_that_hide() {
        let inputs = "A1   \"What\"  @header\nB1   \"Value\"  @header\nC1   \"Source\"  @header\n\
            A2   \"Price\"\nB2   5  @input\nC2   \"Price list\"\n\
            A3   \"Units\"\nB3   6  @input\n\
            A4   \"Growth\"\nB4   7  @input\nC4   \"Needs a source\"\n\
            A5   \"Plain\"\nB5   8";
        let plan = "A1   =Inputs!$B$2*Inputs!$B$3+Inputs!B5\nA2   =Units*2";
        let sheets = [("Inputs", inputs), ("Plan", plan)];
        let names = [("Units", "Inputs!$B$3")];
        let only = |rule: &str| of(rule, &sheets, &names);
        assert_eq!(addresses(&only("input-without-source")), ["Inputs!B3"]);
        assert_eq!(addresses(&only("unused-input")), ["Inputs!B4"]);
        assert_eq!(addresses(&only("input-not-styled")), ["Inputs!B5"]);
        let unnamed = only("unnamed-input");
        assert_eq!(addresses(&unnamed), ["Inputs!B2", "Inputs!B3"]);
        assert!(
            unnamed[0].1.contains("Give it a name") && unnamed[1].1.contains("Write Units there")
        );
    }

    #[test]
    fn a_small_budget_gets_notes_until_it_marks_inputs_and_gives_sources() {
        let severity = |rule: &str, budget: &str| {
            let book = book(&[("Budget", budget)], &[]);
            let rules = [rule.to_string()];
            let found = audit(&model(&book), Scope { rules: Some(&rules), range: None });
            found.into_iter().map(|f| f.severity).collect::<Vec<_>>()
        };
        let styled = |budget| severity("input-not-styled", budget);
        assert_eq!(styled("B1   5\nB2   6\nB3   =B1+B2"), [Severity::Note]);
        assert_eq!(styled("B1   5  @input\nB2   6\nB3   =B1+B2"), [Severity::Warning]);
        let sourced = |source: &str| {
            let budget =
                "A2   \"Rent\"\nB2   5  @input\nA3   \"Food\"\nB3   6  @input\nB4   =B2+B3";
            let heads = "A1   \"What\"  @header\nB1   \"Value\"  @header\nC1   \"Source\"  @header";
            severity("input-without-source", &format!("{heads}\n{budget}\n{source}"))
        };
        assert_eq!(sourced(""), [Severity::Note]);
        assert_eq!(sourced("C2   \"Lease\""), [Severity::Warning]);
    }

    #[test]
    fn a_kit_and_a_scope_choose_what_is_told() {
        let book = bike_share();
        let mut kit = sheet_kit::SheetKit::neutral();
        kit.rules.insert("hard-coded-number".into(), Severity::Error);
        kit.rules.insert("input-without-source".into(), Severity::Off);
        kit.charts.max_series = 1;
        let values = model(&book);
        let model = Model::new(&book, &kit, |at| values.value(at));
        let found = audit(&model, Scope::default());
        let expected = [
            "hard-coded-number Summary!B4",
            "too-many-series Plan!F1",
            "direct-formatting Summary!B2",
        ];
        assert_eq!(list(&found), expected);
        let range = model.locate("Summary!A3:B9", None);
        assert_eq!(list(&audit(&model, Scope { range, rules: None })), expected[..1]);
    }

    #[test]
    fn an_error_of_its_own_is_told_beside_one_that_was_caught() {
        let rows = "A1   #N/A\nB1   0\nC1   =IF(TRUE,5,A1)/B1";
        let found = of("formula-error", &[("Plan", rows)], &[]);
        assert_eq!(addresses(&found), ["Plan!C1"]);
        assert!(found[0].1.contains("It divides by Plan!B1"));
        // Text that reads as a number is calculated with.
        let rows = "A3   \"12\"\nA4   \"n/a\"\nB1   =A3+A4";
        let found = of("formula-error", &[("Plan", rows)], &[]);
        assert!(found[0].1.contains("Plan!A4"), "{found:?}");
    }

    #[test]
    fn a_scope_finds_every_place_of_a_finding() {
        let rows = "A1   =D5\nD5   =A1\nB2   1  style:quiet\nF10   2  style:quiet";
        let book = book(&[("Plan", rows)], &[]);
        let model = model(&book);
        for (cell, rule) in [("Plan!F10", "direct-formatting"), ("Plan!D5", "circular-reference")] {
            let found = audit(&model, Scope { range: model.locate(cell, None), rules: None });
            assert!(found.iter().any(|f| f.rule == rule), "{cell} {found:?}");
        }
    }

    #[test]
    fn fill_runs_that_overlap_and_what_was_typed_in_them() {
        let rows = "B1   1\nC1   2\nD1   3\nE1   4\nB2   =B1*2  fill:B2:E4\n\
            B3   =B1*3\nC3   =C1*3\nC4   blank\nD4   7\nE4   8";
        let mut book = book(&[("Plan", rows)], &[]);
        let id = book.sheet_order()[0].to_string();
        let cells = &mut book.sheets.get_mut(&id).unwrap().cells.cells;
        cells.get_mut(&"B3".parse().unwrap()).unwrap().fill = Some(Fill { rows: 1, cols: 4 });
        let rules = ["broken-pattern".to_string()];
        let found = audit(&model(&book), Scope { rules: Some(&rules), range: None });
        let found: Vec<_> = found.into_iter().map(|f| (f.address, f.message)).collect();
        assert_eq!(addresses(&found), ["Plan!B3", "Plan!C4", "Plan!D4:E4"]);
        assert!(found[2].1.starts_with("They hold typed values among cells with a formula."));
        let rows = "B1   1\nC1   2\nD1   3\nB2   =B1*2  fill:B2:D2\nC2   \"n/a\"";
        assert_eq!(addresses(&of("broken-pattern", &[("Plan", rows)], &[])), ["Plan!C2"]);
    }

    #[test]
    fn codes_in_a_lookup_column_are_no_numbers_to_add_up() {
        let rows = "A2   \"4001\"\nA3   \"4002\"\nB2   5\nB3   \"6\"\nD1   =SUMIF(A2:A3,\"4001\",B2:B3)\n\
            D2   =SUMIFS(B2:B3,A2:A3,\"4001\")";
        assert_eq!(addresses(&of("text-reference", &[("Plan", rows)], &[])), ["Plan!B3"]);
        let rows = "B1   =SUM(J1:J9)/ROWS(J1:J9)\nB2   =ROWS(J1:J9)";
        assert_eq!(addresses(&of("empty-reference", &[("Plan", rows)], &[])), ["Plan!B1"]);
    }

    #[test]
    fn loops_that_formulas_pick_as_they_run_are_told_too() {
        let mut book = book(&[("Plan", "A1   =B1\nB1   =A1\nD1   =OFFSET(C1,0,1)\nE1   =D1")], &[]);
        book.workbook.watched.clear();
        let kit = sheet_kit::SheetKit::neutral();
        let circular = |at: CellRef| match at.cell.row {
            1 if at.cell.col != 3 && at.cell.col < 6 => {
                CellValue::Error { error: ErrorCode::Circular }
            }
            _ => CellValue::Blank,
        };
        let model = Model::new(&book, &kit, circular);
        let rules = ["circular-reference".to_string()];
        let found = audit(&model, Scope { rules: Some(&rules), range: None });
        assert_eq!(list(&found), ["circular-reference Plan!A1", "circular-reference Plan!D1"]);
    }

    #[test]
    fn rules_for_cells_use_inputs_too() {
        let mut book = book(
            &[
                ("Plan", "B4   1\nB5   2"),
                ("Inputs", "B7   3  @input\nB8   4  @input\nF2   5  @input"),
            ],
            &[],
        );
        let id = book.sheet_order()[0].to_string();
        let settings = &mut book.sheets.get_mut(&id).unwrap().settings;
        *settings = serde_json::from_value(serde_json::json!({
            "version": 1,
            "conditional": [
                { "range": "B4:B5", "rule": "formula", "formula": "=B4<Inputs!$B$7", "style": "low" },
            ],
            "validation": [{ "range": "B4:B5", "type": "list", "source": "Inputs!$F$2:$F$6" }],
        }))
        .unwrap();
        let unused = |book: &sheet_model::book::Book| {
            let found = audit(&model(book), Scope::default());
            let unused = found.iter().filter(|f| f.rule == "unused-input");
            unused.map(|f| f.address.clone()).collect::<Vec<_>>()
        };
        assert_eq!(unused(&book), ["Inputs!B8"]);
        let pivot = serde_json::json!({
            "version": 1, "name": "ByDay", "source": "Rides", "at": "Plan!D1",
            "values": [{ "as": "count" }],
            "filters": [{ "column": "Day", "op": "equal", "value": { "ref": "Inputs!B8" } }],
        });
        book.pivots.insert("by-day".into(), serde_json::from_value(pivot).unwrap());
        assert_eq!(unused(&book), [""; 0]);
    }

    #[test]
    fn errors_that_arrays_fill_and_gaps_that_reach_a_total() {
        let rows = "A1   1\nA2   0\nB1   =5/A1:A2\nD1   =B2+1";
        let sheets = book(&[("Plan", rows)], &[]);
        let kit = sheet_kit::SheetKit::neutral();
        let model = Model::new(&sheets, &kit, |at| match at.cell.to_string().as_str() {
            "A1" | "B1" => CellValue::Number(1.0),
            "A2" => CellValue::Number(0.0),
            "B2" | "D1" => CellValue::Error { error: ErrorCode::Div0 },
            _ => CellValue::Blank,
        });
        let rules = ["formula-error".to_string()];
        let found = audit(&model, Scope { rules: Some(&rules), range: None });
        assert_eq!(list(&found), ["formula-error Plan!B2"]);
        assert!(
            found[0].message.ends_with("One more cell shows an error because of it."),
            "{found:?}"
        );

        let found = of("formula-error", &[("Plan", "B1   5\nB3   #N/A\nB6   =SUM(B1:B5)")], &[]);
        assert_eq!(addresses(&found), ["Plan!B6"]);
        assert!(found[0].1.contains("It reads Plan!B3, where #N/A stands on purpose."));
    }

    #[test]
    fn a_rule_that_names_its_first_cell_twice_moves_all_the_same() {
        let mut book = book(&[("Plan", "A1   1  @input\nA2   2  @input\nA6   3  @input")], &[]);
        let id = book.sheet_order()[0].to_string();
        book.sheets.get_mut(&id).unwrap().settings = serde_json::from_value(serde_json::json!({
            "version": 1,
            "conditional": [
                { "range": "A1:A5", "rule": "formula", "formula": "=$A$1<A1", "style": "low" },
            ],
        }))
        .unwrap();
        let rules = ["unused-input".to_string()];
        let found = audit(&model(&book), Scope { rules: Some(&rules), range: None });
        assert_eq!(list(&found), ["unused-input Plan!A6"]);
    }

    #[test]
    fn a_source_column_needs_no_header_role() {
        let rows = "B1   \"Value\"\nC1   \"Source\"\nB2   1  @input\nC2   \"Price list\"\nB3   2  @input\n\
            C3   \"Survey\"\nB4   3  @input";
        let found = of("input-without-source", &[("Plan", rows)], &[]);
        assert_eq!(addresses(&found), ["Plan!B4"]);
    }
}
