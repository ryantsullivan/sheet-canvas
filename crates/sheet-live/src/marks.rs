//! How the rules in a sheet's `conditional` list make its cells look, the way Excel reads them.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use serde::Serialize;
use sheet_model::files::{
    Comparison, Conditional, ConditionalRule, IconSet, Op, Operand, StopAt, StopEnd,
};
use sheet_model::style::{Hue, Line};
use sheet_model::{CellPos, CellRange, CellStyle, CellValue, Color, Date};

use crate::aside;
use crate::limits;
use crate::session::Session;
use crate::sparks::Drawn;
use crate::wire::Files;

/// What rules do to one cell, over the look it has, and the chart in it. `CellMark` in `grid/src/model.ts`.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Mark {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub style: Option<CellStyle>,
    /// The fill that a colour scale gives, in place of any other.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scale: Option<Blend>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bar: Option<Bar>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<Icon>,
    /// The small chart that its own formula draws.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spark: Option<Drawn>,
    /// The color of the choice that the cell holds, drawn around its words.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pill: Option<Hue>,
    /// A checkbox in place of the cell's TRUE or FALSE, and whether it is ticked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub check: Option<bool>,
}

/// A colour between two others. They can be tokens, which only the one who draws can mix.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Blend {
    pub from: Color,
    pub to: Color,
    /// How far it is on the way, from 0 to 1.
    pub part: f64,
}

/// A bar in the cell, from one part of its width to another.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Bar {
    pub from: f64,
    pub to: f64,
    pub color: Color,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Icon {
    pub set: IconSet,
    /// Which one of the set, from 0 for the lowest.
    pub at: u8,
}

/// A formula of a rule, which the calculation has on a sheet of its own.
#[derive(Clone, Debug, PartialEq)]
pub struct Probe {
    pub sheet: String,
    /// The place of the rule in the sheet's list.
    pub rule: usize,
    /// 0 for its formula or value, and 1 for its upper end.
    pub which: usize,
    pub formula: String,
    /// The cell that the formula is written for.
    pub first: CellPos,
    /// Its place among all of them.
    pub place: usize,
}

/// The rules of a sheet that can be read, with their places in its list.
pub fn rules_of(files: &Files, sheet: &str) -> Vec<(usize, Conditional)> {
    let settings = files.parts.get(&format!("sheets/{sheet}.json"));
    let list = settings.and_then(|s| s.get("conditional")).and_then(|list| list.as_array());
    let list = list.into_iter().flatten().enumerate();
    list.filter_map(|(at, rule)| Some((at, serde_json::from_value(rule.clone()).ok()?))).collect()
}

/// Every formula in the rules of a workbook.
pub fn probes(files: &Files, order: &[String]) -> Vec<Probe> {
    let mut out: Vec<Probe> = Vec::new();
    for sheet in order {
        for (rule, one) in rules_of(files, sheet) {
            let texts = match &one.rule {
                ConditionalRule::Formula { formula, .. } => [Some(formula), None],
                ConditionalRule::Cell { when, .. } => {
                    [Some(&when.value), when.to.as_ref()].map(|operand| match operand {
                        Some(Operand::Text(text)) => Some(text),
                        _ => None,
                    })
                }
                _ => [None, None],
            };
            for (which, text) in texts.into_iter().enumerate() {
                if let Some(formula) = text.filter(|text| text.starts_with('=')) {
                    let (sheet, first, place) = (sheet.clone(), one.range.start, out.len());
                    out.push(Probe { sheet, rule, which, formula: formula.clone(), first, place });
                }
            }
        }
    }
    out
}

/// What a rule needs to know about all the numbers it is for.
#[derive(Clone, Debug, Default)]
pub struct Measured {
    /// The lowest and the highest, when there are any.
    ends: Option<(f64, f64)>,
    /// Where the colours of a scale are.
    stops: Vec<f64>,
}

impl Session {
    /// The cells of a range that rules, checkboxes and colored choices make look different, or that draw a small chart.
    pub fn marks(&self, sheet: &str, range: CellRange) -> BTreeMap<CellPos, Mark> {
        let sparks = self.sparks(sheet, range).into_iter();
        let mut out: BTreeMap<CellPos, Mark> = sparks
            .map(|(pos, spark)| (pos, Mark { spark: Some(spark), ..Mark::default() }))
            .collect();
        limits::mark(self, sheet, range, &mut out);
        let rules = rules_of(self.files(), sheet);
        if rules.is_empty() {
            return out;
        }
        let styles = self.styles();
        // The formulas of all of them are worked out together, which is quicker.
        let part = |rule: usize| shared(range, rules.iter().find(|(at, _)| *at == rule)?.1.range);
        let asked = self.probes.iter().filter(|probe| probe.sheet == sheet);
        let asked: Vec<_> = asked.filter_map(|p| Some((p, part(p.rule)?))).collect();
        let worked = aside::work_out(self, &self.probes, &asked);
        let keys = asked.iter().map(|(probe, _)| (probe.rule, probe.which));
        let mut worked: BTreeMap<_, _> = keys.zip(worked).collect();
        let mut probe = |key: (usize, usize)| worked.remove(&key).unwrap_or_default();
        // The first rule that says something about a cell counts, so each goes under those before it.
        for (at, one) in rules {
            let Some(part) = shared(range, one.range) else { continue };
            let cells = aside::cells(part);
            match &one.rule {
                ConditionalRule::Cell { when, style } => {
                    let Some(style) = styles.get(style).map(allowed) else { continue };
                    // Without its upper end it means nothing, and the exporter refuses it.
                    if when.to.is_none() && matches!(when.op, Op::Between | Op::NotBetween) {
                        continue;
                    }
                    let mut of = |which, operand: Option<&Operand>| match operand {
                        Some(Operand::Text(text)) if text.starts_with('=') => {
                            Limit::Each(probe((at, which)))
                        }
                        Some(Operand::Text(text)) => Limit::One(match text.parse::<Date>() {
                            Ok(date) => CellValue::Number(date.serial()),
                            Err(_) => CellValue::Text(text.clone()),
                        }),
                        Some(Operand::Number(n)) => Limit::One(CellValue::Number(*n)),
                        None => Limit::One(CellValue::Blank),
                    };
                    let (value, to) = (of(0, Some(&when.value)), of(1, when.to.as_ref()));
                    for pos in cells {
                        let (Some(value), Some(to)) = (value.at(pos), to.at(pos)) else { continue };
                        if holds(when, &self.value(sheet, pos), value, to) {
                            under(out.entry(pos).or_default(), &style);
                        }
                    }
                }
                ConditionalRule::Formula { style, .. } => {
                    let Some(style) = styles.get(style).map(allowed) else { continue };
                    for (pos, value) in probe((at, 0)) {
                        let yes = match value {
                            CellValue::Bool(yes) => yes,
                            CellValue::Number(n) => n != 0.0,
                            _ => false,
                        };
                        if yes {
                            under(out.entry(pos).or_default(), &style);
                        }
                    }
                }
                rule => {
                    let known = self.measure(sheet, at, &one);
                    let Some(ends) = known.ends else { continue };
                    for pos in cells {
                        if let CellValue::Number(n) = self.value(sheet, pos) {
                            graded(out.entry(pos).or_default(), rule, n, ends, &known.stops);
                        }
                    }
                }
            }
        }
        out.retain(|_, mark| *mark != Mark::default());
        out
    }

    /// Reads all the numbers of a rule once, until something changes.
    fn measure(&self, sheet: &str, at: usize, one: &Conditional) -> Measured {
        let key = (sheet.to_string(), at);
        if let Some(known) = self.measured.borrow().get(&key) {
            return known.clone();
        }
        let mut numbers: Vec<f64> = Vec::new();
        for (pos, _) in self.held(sheet, one.range) {
            if let CellValue::Number(n) = self.value(sheet, pos) {
                numbers.push(n);
            }
        }
        numbers.sort_by(f64::total_cmp);
        let ends = numbers.first().copied().zip(numbers.last().copied());
        let stops = match (&one.rule, ends) {
            (ConditionalRule::ColorScale { stops }, Some((low, high))) => {
                let place = |at: &StopAt| match at {
                    StopAt::End(StopEnd::Min) => low,
                    StopAt::End(StopEnd::Max) => high,
                    StopAt::Number(n) => *n,
                    StopAt::Percentile { percentile, .. } => {
                        let at = (percentile / 100.0).clamp(0.0, 1.0) * (numbers.len() - 1) as f64;
                        let (below, above) = (at.floor() as usize, at.ceil() as usize);
                        numbers[below] + (numbers[above] - numbers[below]) * at.fract()
                    }
                };
                stops.iter().map(|stop| place(&stop.at)).collect()
            }
            _ => Vec::new(),
        };
        let known = Measured { ends, stops };
        self.measured.borrow_mut().insert(key, known.clone());
        known
    }
}

/// What a cell is compared with: the same for all of them, or a formula's result for each.
enum Limit {
    One(CellValue),
    Each(BTreeMap<CellPos, CellValue>),
}

impl Limit {
    fn at(&self, pos: CellPos) -> Option<&CellValue> {
        match self {
            Self::One(value) => Some(value),
            Self::Each(values) => values.get(&pos),
        }
    }
}

pub(crate) fn shared(a: CellRange, b: CellRange) -> Option<CellRange> {
    let start = CellPos::new(a.start.row.max(b.start.row), a.start.col.max(b.start.col));
    let end = CellPos::new(a.end.row.min(b.end.row), a.end.col.min(b.end.col));
    (start.row <= end.row && start.col <= end.col).then(|| CellRange::new(start, end))
}

/// What a rule can change in Excel, which leaves the size and the place of text alone.
fn allowed(style: &CellStyle) -> CellStyle {
    let CellStyle { bold, italic, underline, strike, color, fill, border, .. } = style.clone();
    let on = |set: Option<bool>| set.filter(|on| *on);
    let mut border = border;
    for side in
        border.iter_mut().flat_map(|b| [&mut b.top, &mut b.right, &mut b.bottom, &mut b.left])
    {
        if let Some(edge) = side
            && matches!(edge.line, Line::Medium | Line::Thick | Line::Double)
        {
            edge.line = Line::Thin;
        }
    }
    CellStyle {
        bold: on(bold),
        italic: on(italic),
        underline: on(underline),
        strike: on(strike),
        color,
        fill,
        border,
        ..CellStyle::default()
    }
}

/// Puts a style under what the rules before it said.
fn under(mark: &mut Mark, style: &CellStyle) {
    let mut style = style.clone();
    if mark.scale.is_some() {
        style.fill = None;
    }
    mark.style = Some(match &mark.style {
        Some(over) => style.with(over),
        None => style,
    });
}

/// The scale, bar or icon of a number, unless a rule before this one gave the cell one.
fn graded(mark: &mut Mark, rule: &ConditionalRule, n: f64, (low, high): (f64, f64), at: &[f64]) {
    match rule {
        ConditionalRule::ColorScale { stops } => {
            let filled = mark.style.as_ref().is_some_and(|style| style.fill.is_some());
            if filled || mark.scale.is_some() || stops.len() < 2 {
                return;
            }
            // The two stops that the number is between, or the nearest two.
            let next = at.iter().skip(1).position(|stop| n <= *stop);
            let first = next.unwrap_or(at.len() - 2);
            let (a, b) = (at[first], at[first + 1]);
            let part = if n <= a { 0.0 } else { ((n - a) / (b - a)).clamp(0.0, 1.0) };
            let (from, to) = (stops[first].color.clone(), stops[first + 1].color.clone());
            mark.scale = Some(Blend { from, to, part });
        }
        ConditionalRule::DataBar { color } if mark.bar.is_none() => {
            // Bars start at zero, which is inside the cell when some numbers are below it.
            let (low, high) = (low.min(0.0), high.max(0.0));
            let place = |n: f64| if high > low { (n - low) / (high - low) } else { 0.0 };
            let (from, to) = (place(n.min(0.0)), place(n.max(0.0)));
            let color = if n < 0.0 { Color::token("danger") } else { color.clone() };
            if to > from {
                mark.bar = Some(Bar { from, to, color });
            }
        }
        ConditionalRule::Icons { set, reverse } if mark.icon.is_none() => {
            let limits: &[f64] = match set {
                IconSet::Arrows5 | IconSet::Ratings5 => &[0.2, 0.4, 0.6, 0.8],
                _ => &[0.33, 0.67],
            };
            let above = limits.iter().filter(|part| n >= low + (high - low) * **part).count();
            let at = if *reverse { limits.len() - above } else { above } as u8;
            mark.icon = Some(Icon { set: *set, at });
        }
        _ => {}
    }
}

pub(crate) fn holds(
    when: &Comparison,
    cell: &CellValue,
    value: &CellValue,
    to: &CellValue,
) -> bool {
    let Some(first) = compare(cell, value) else { return false };
    let between = || Some(first.is_ge() && compare(cell, to)?.is_le());
    match when.op {
        Op::Equal => first.is_eq(),
        Op::NotEqual => first.is_ne(),
        Op::Greater => first.is_gt(),
        Op::Less => first.is_lt(),
        Op::GreaterOrEqual => first.is_ge(),
        Op::LessOrEqual => first.is_le(),
        Op::Between => between().unwrap_or(false),
        Op::NotBetween => between().is_some_and(|inside| !inside),
    }
}

/// Whether two values are the same in a formula, where capitals make no difference.
pub(crate) fn alike(a: &CellValue, b: &CellValue) -> bool {
    *a != CellValue::Blank && *b != CellValue::Blank && compare(a, b).is_some_and(Ordering::is_eq)
}

/// How two values stand to each other in a formula: numbers come before texts, texts before FALSE and
/// TRUE, and an empty cell is a zero, an empty text or FALSE. Nothing about an error.
fn compare(a: &CellValue, b: &CellValue) -> Option<Ordering> {
    use CellValue::{Blank, Bool, Error, Number, Text};
    let rank = |value: &CellValue| match value {
        Text(_) => 1,
        Bool(_) => 2,
        _ => 0,
    };
    Some(match (a, b) {
        (Error { .. }, _) | (_, Error { .. }) => return None,
        (Blank, Blank) => Ordering::Equal,
        (Blank, Text(b)) => "".cmp(b.as_str()),
        (Text(a), Blank) => a.as_str().cmp(""),
        (Blank, Bool(b)) => false.cmp(b),
        (Bool(a), Blank) => a.cmp(&false),
        (Blank, Number(b)) => numbers(0.0, *b),
        (Number(a), Blank) => numbers(*a, 0.0),
        (Number(a), Number(b)) => numbers(*a, *b),
        (Text(a), Text(b)) => a.to_lowercase().cmp(&b.to_lowercase()),
        (Bool(a), Bool(b)) => a.cmp(b),
        _ => rank(a).cmp(&rank(b)),
    })
}

/// Excel compares fifteen digits, so that 0.1 + 0.2 is 0.3.
fn numbers(a: f64, b: f64) -> Ordering {
    if (a - b).abs() <= a.abs().max(b.abs()) * 1e-15 { Ordering::Equal } else { a.total_cmp(&b) }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};
    use sheet_kit::SheetKit;
    use yrs::{Doc, Transact};

    use super::*;
    use crate::session::tests::files;
    use crate::wire::{self, Wire};

    /// A sheet called "Unit costs" with some rules, and one before it.
    fn session(cells: &str, rules: Value) -> Session {
        let text = format!("# sheet: Unit costs\n{cells}");
        let book = json!({"version": 1, "name": "Fleet", "sheets": [{"id": "other"}, {"id": "costs"}],
            "names": [{"name": "Limit", "ref": "'Unit costs'!$D$1", "sheet": "costs"}]});
        let mut files = files(&[("other", "# sheet: Other\nA1 99\n"), ("costs", &text)], book);
        let styles = json!({"version": 1, "styles": {
            "low": {"color": "danger", "bold": true}, "high": {"fill": "success", "bold": false}}});
        files.parts.insert("styles.json".into(), styles);
        files.parts.insert("sheets/costs.json".into(), json!({"version": 1, "conditional": rules}));
        let doc = Doc::new();
        wire::write(&mut doc.transact_mut(), &Wire::changes(&Wire::default(), &files.wire()));
        let mut session =
            Session::new("t", SheetKit::neutral(), Box::new(sheet_calc::Engine::new()));
        session.sync(&doc);
        assert_eq!(session.calc_problem(), None);
        session
    }

    /// The marks of a range, as the page gets them.
    fn marks(session: &Session, range: &str) -> Value {
        let marks = session.marks("costs", range.parse().unwrap());
        marks.into_iter().map(|(pos, mark)| (pos.to_string(), json!(mark))).collect()
    }

    /// The cells of a range that a rule holds for.
    fn hit(cells: &str, rule: Value, range: &str) -> String {
        let session = session(cells, json!([rule]));
        let marks = session.marks("costs", range.parse().unwrap());
        marks.keys().map(ToString::to_string).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn a_rule_compares_as_a_formula_does() {
        let cells = "A1 1\nA2 =0.1+0.2\nA3 \"Pear\"\nA4 TRUE\nA6 =1/0\nA7 2027-01-31\nD1 1\n";
        let when = |op: &str, value: Value| {
            let rule =
                json!({"range": "A1:A7", "rule": "cell", "op": op, "value": value, "style": "low"});
            hit(cells, rule, "A1:C9")
        };
        // A text and TRUE are more than any number, and an empty cell is a zero.
        assert_eq!(when("greater", json!(0.5)), "A1 A3 A4 A7");
        assert_eq!(when("less", json!(0.5)), "A2 A5");
        assert_eq!(when("equal", json!(0.3)), "A2");
        assert_eq!(when("equal", json!("pear")), "A3");
        assert_eq!(when("equal", json!("2027-01-31")), "A7");
        // An error is nothing that can be compared.
        assert_eq!(when("notEqual", json!(1)), "A2 A3 A4 A5 A7");
        assert_eq!(when("greaterOrEqual", json!("=$D$1")), "A1 A3 A4 A7");
        assert_eq!(when("less", json!("=1/0")), "");
        let between = json!({"range": "A1:A7", "rule": "cell", "op": "between", "value": 0, "to": "=D$1", "style": "low"});
        assert_eq!(hit(cells, between.clone(), "A1:A7"), "A1 A2 A5");
        let outside = json!({"range": "A1:A7", "rule": "cell", "op": "notBetween", "value": 0, "to": 1, "style": "low"});
        assert_eq!(hit(cells, outside, "A1:A7"), "A3 A4 A7");
    }

    #[test]
    fn a_formula_is_worked_out_for_each_cell() {
        let cells = "A1 5\nA2 15\nA3 25\nB2 1\nD1 10\n";
        let rule = |formula: &str| json!({"range": "A1:B4", "rule": "formula", "formula": formula, "style": "low"});
        // Written for the first cell; the parts held by `$` stay.
        assert_eq!(hit(cells, rule("=$A1>$D$1"), "A1:C9"), "A2 B2 A3 B3");
        assert_eq!(hit(cells, rule("=$A1>Limit"), "A1:C9"), "A2 B2 A3 B3");
        assert_eq!(hit(cells, rule("=MOD(ROW(),2)=0"), "A1:C9"), "A2 B2 A4 B4");
        assert_eq!(hit(cells, rule("=COUNTIF($A:$A,A1)=1"), "A1:C9"), "A1 A2 A3");
        assert_eq!(hit(cells, rule("=A1+Other!$A$1=104"), "A1:C9"), "A1");
        assert_eq!(hit(cells, rule("=\"yes\""), "A1:C9"), "");
        assert_eq!(hit(cells, rule("=NOSUCH(A1)"), "A1:C9"), "");
        // Of several values, the first counts.
        assert_eq!(hit(cells, rule("=$A1=$A$2:$A$4"), "A1:C9"), "A2 B2");
        // A rule can ask about formulas.
        let sums = "A1 5\nA2 =A1\nA3 =SUBTOTAL(9,A1:A2)\n";
        assert_eq!(hit(sums, rule("=ISFORMULA(A1)"), "A1:C9"), "A2 A3");
        assert_eq!(hit(sums, rule("=SUBTOTAL(9,$A$1:$A$3)=A1*2"), "A1:C9"), "A1 A2");
        // What asks for its own sheet gets the one that the rule is on.
        assert_eq!(hit(cells, rule("=INDIRECT(\"A\"&ROW())>5"), "A1:C9"), "A2 B2 A3 B3");
        assert_eq!(hit(cells, rule("=A1+INDIRECT(\"Other!A1\")=104"), "A1:C9"), "A1");
        assert_eq!(hit(cells, rule("=AND(SHEET()=2,SHEETS()=2,A1=5)"), "A1:C9"), "A1");
    }

    #[test]
    fn a_rule_leaves_the_workbook_alone() {
        let cells = "A1 5\nA2 =RAND()\nA3 =SHEETS()\nA4 =A2*2\n";
        let rules = json!([{"range": "A1:B9", "rule": "formula", "formula": "=A1>4", "style": "low"},
            {"range": "A1:B9", "rule": "formula", "formula": "=A1=$A$4/2", "style": "high"}]);
        let session = session(cells, rules);
        let value = |a1: &str| session.value("costs", a1.parse().unwrap());
        let was = value("A2");
        // The random number that shows is the one that the rule sees.
        assert_eq!(
            marks(&session, "A1:A3"),
            json!({"A1": {"style": {"bold": true, "color": "danger"}}, "A2": {"style": {"fill": "success"}}})
        );
        marks(&session, "A4:B9");
        assert_eq!((value("A2"), value("A3")), (was, CellValue::Number(2.0)));
        assert!(session.failed().is_empty());
    }

    #[test]
    fn a_rule_does_what_excel_can_do() {
        let cells = "A1 5\nA2 =1/0\n";
        let open = json!({"range": "A1:A9", "rule": "cell", "op": "notBetween", "value": 1, "style": "low"});
        assert_eq!(hit(cells, open, "A1:A9"), "");
        let line = json!({"bold": false, "italic": true, "border": {"bottom": {"line": "thick"}, "top": {"line": "dashed"}}});
        let shown = json!(allowed(&serde_json::from_value(line).unwrap()));
        assert_eq!(
            shown,
            json!({"italic": true, "border": {"bottom": {"line": "thin"}, "top": {"line": "dashed"}}})
        );
    }

    #[test]
    fn the_first_rule_counts_and_the_others_add_to_it() {
        let session = session(
            "A1 1\nA2 9\n",
            json!([
                {"range": "A1:A2", "rule": "cell", "op": "less", "value": 5, "style": "low"},
                {"range": "A1:A2", "rule": "cell", "op": "less", "value": 10, "style": "high"},
                {"range": "A1:A2", "rule": "colorScale", "stops": [{"at": "min", "color": "surface"}, {"at": "max", "color": "accent"}]},
                {"range": "A1:A2", "rule": "nonsense"},
                {"range": "A1:A2", "rule": "icons", "set": "arrows3"}
            ]),
        );
        assert_eq!(
            marks(&session, "A1:A2"),
            json!({"A1": {"style": {"bold": true, "color": "danger", "fill": "success"}, "icon": {"set": "arrows3", "at": 0}},
                "A2": {"style": {"fill": "success"}, "icon": {"set": "arrows3", "at": 2}}})
        );
    }

    #[test]
    fn numbers_are_graded_among_all_of_their_range() {
        let cells = "A1 -10\nA2 0\nA3 10\nA4 30\nA5 \"none\"\n";
        let scale = session(
            cells,
            json!([{"range": "A1:A9", "rule": "colorScale", "stops": [
                {"at": "min", "color": "danger"}, {"at": {"percentile": 50}, "color": "surface"}, {"at": 25, "color": "success"}]}]),
        );
        // Only some of the cells are asked for, and the middle is still that of all of them.
        assert_eq!(
            marks(&scale, "A2:A5"),
            json!({"A2": {"scale": {"from": "danger", "to": "surface", "part": 2.0 / 3.0}},
                "A3": {"scale": {"from": "surface", "to": "success", "part": 0.25}},
                "A4": {"scale": {"from": "surface", "to": "success", "part": 1.0}}})
        );
        let bars =
            session(cells, json!([{"range": "A1:A9", "rule": "dataBar", "color": "accent"}]));
        assert_eq!(
            marks(&bars, "A1:A9"),
            json!({"A1": {"bar": {"from": 0.0, "to": 0.25, "color": "danger"}},
                "A3": {"bar": {"from": 0.25, "to": 0.5, "color": "accent"}},
                "A4": {"bar": {"from": 0.25, "to": 1.0, "color": "accent"}}})
        );
        let icons = |rule: Value| {
            let session = session(cells, json!([rule]));
            let marks = session.marks("costs", "A1:A9".parse().unwrap());
            marks.values().map(|mark| mark.icon.unwrap().at).collect::<Vec<_>>()
        };
        assert_eq!(
            icons(json!({"range": "A1:A9", "rule": "icons", "set": "lights3"})),
            [0, 0, 1, 2]
        );
        assert_eq!(
            icons(json!({"range": "A1:A9", "rule": "icons", "set": "ratings5"})),
            [0, 1, 2, 4]
        );
        assert_eq!(
            icons(json!({"range": "A1:A9", "rule": "icons", "set": "ratings5", "reverse": true})),
            [4, 3, 2, 0]
        );
    }

    #[test]
    fn rules_follow_what_changes() {
        let rule =
            json!({"range": "A1:A3", "rule": "formula", "formula": "=A1>$D$1", "style": "low"});
        let mut files = files(
            &[("plan", "# sheet: Plan\nA1 5\nA2 15\nD1 10\n")],
            json!({"version": 1, "name": "Fleet", "sheets": [{"id": "plan"}]}),
        );
        files.parts.insert("styles.json".into(), json!({"styles": {"low": {"bold": true}}}));
        files.parts.insert("sheets/plan.json".into(), json!({"conditional": [rule]}));
        let doc = Doc::new();
        wire::write(&mut doc.transact_mut(), &Wire::changes(&Wire::default(), &files.wire()));
        let mut session =
            Session::new("t", SheetKit::neutral(), Box::new(sheet_calc::Engine::new()));
        session.sync(&doc);
        let hit = |session: &Session| {
            let marks = session.marks("plan", "A1:A9".parse().unwrap());
            marks.keys().map(ToString::to_string).collect::<Vec<_>>().join(" ")
        };
        assert_eq!(hit(&session), "A2");
        let mut txn = doc.transact_mut();
        session
            .change(&mut txn, |draft| {
                let line =
                    sheet_model::cells::CellLine::new(sheet_model::cells::Content::Number(1.0));
                draft.sheet("plan").unwrap().set(CellPos::new(1, 4), Some(line));
                Ok(())
            })
            .unwrap();
        assert_eq!(hit(&session), "A1 A2");
        // Another formula in the rule is calculated from then on.
        session
            .change(&mut txn, |draft| {
                let rules = draft.part("sheets/plan.json");
                rules["conditional"][0]["formula"] = "=A1=5".into();
                Ok(())
            })
            .unwrap();
        assert_eq!(hit(&session), "A1");
    }
}
