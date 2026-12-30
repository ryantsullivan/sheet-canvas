//! What is inside formulas: typed numbers, empty cells and text they read, and units that do not mix.

use std::collections::{HashMap, HashSet};

use sheet_model::calc::{CellRef, RangeRef};
use sheet_model::cells::Content;
use sheet_model::{CellPos, CellRange, CellValue, ErrorCode, Role};

use super::Audit;
use crate::cause::{error, one_cell, text_operands};
use crate::model::{Model, is_number};
use crate::parse::{Expr, Kind, Op, parse};

/// Numbers that only turn one unit into another, when a formula multiplies or divides by them.
const CONVERSIONS: [f64; 10] =
    [4.0, 7.0, 12.0, 24.0, 52.0, 60.0, 100.0, 365.0, 1_000.0, 1_000_000.0];

/// Functions with arguments that are positions, digits or choices and not figures: from this one on,
/// counted from 0.
const OPTIONS: [(&str, usize); 38] = [
    ("ROUND", 1),
    ("ROUNDUP", 1),
    ("ROUNDDOWN", 1),
    ("MROUND", 1),
    ("TRUNC", 1),
    ("CEILING", 1),
    ("FLOOR", 1),
    ("INDEX", 1),
    ("VLOOKUP", 2),
    ("HLOOKUP", 2),
    ("MATCH", 2),
    ("XLOOKUP", 4),
    ("XMATCH", 2),
    ("OFFSET", 1),
    ("INDIRECT", 1),
    ("LEFT", 1),
    ("RIGHT", 1),
    ("MID", 1),
    ("REPT", 1),
    ("FIND", 2),
    ("SEARCH", 2),
    ("SUBSTITUTE", 3),
    ("TEXT", 1),
    ("DATE", 1),
    ("EDATE", 1),
    ("EOMONTH", 1),
    ("WEEKDAY", 1),
    ("WEEKNUM", 1),
    ("YEARFRAC", 2),
    ("LARGE", 1),
    ("SMALL", 1),
    ("RANK", 2),
    ("LOG", 1),
    ("TAKE", 1),
    ("DROP", 1),
    ("CHOOSECOLS", 1),
    ("CHOOSEROWS", 1),
    ("SORT", 1),
];
/// Functions whose first arguments, this many, are such choices.
const FIRST_OPTIONS: [(&str, usize); 4] =
    [("SUBTOTAL", 1), ("AGGREGATE", 2), ("CHOOSE", 1), ("SEQUENCE", 1)];

/// Functions that ask whether a cell is empty, so reading an empty one is their point.
const ASKS_IF_EMPTY: [&str; 6] = ["ISBLANK", "COUNTA", "COUNTBLANK", "COUNT", "TYPE", "CELL"];

/// Functions that stand at the end of a list and go over all of it.
const TOTALS: [&str; 7] = ["SUM", "AVERAGE", "MIN", "MAX", "COUNT", "COUNTA", "SUBTOTAL"];

/// How many cells of one range are looked at for their units.
const MOST_UNITS: usize = 1_000;

/// What a number format says a number is. Plain numbers say nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Unit {
    Currency(String),
    Percent,
    Date,
}

impl Unit {
    /// Reads it from an Excel format code.
    fn of(code: &str) -> Option<Self> {
        let mut letters = String::new();
        let mut symbol = None;
        let mut chars = code.split(';').next().unwrap_or_default().chars();
        while let Some(c) = chars.next() {
            match c {
                '"' => {
                    let text: String = chars.by_ref().take_while(|c| *c != '"').collect();
                    symbol = symbol.or_else(|| currency(text.trim()));
                }
                '\\' | '_' | '*' => _ = chars.next(),
                // `[$€-407]` is a currency, `[$-409]` a language and `[Red]` a colour.
                '[' => {
                    let text: String = chars.by_ref().take_while(|c| *c != ']').collect();
                    let sign = text.strip_prefix('$').and_then(|t| t.split('-').next());
                    symbol = symbol.or_else(|| sign.filter(|s| !s.is_empty()).map(str::to_string));
                }
                '$' | '€' | '£' | '¥' => symbol = symbol.or_else(|| Some(c.to_string())),
                '%' => return Some(Self::Percent),
                c => letters.push(c.to_ascii_lowercase()),
            }
        }
        if let Some(symbol) = symbol {
            return Some(Self::Currency(symbol));
        }
        (letters != "general" && letters.contains(['y', 'd', 'm'])).then_some(Self::Date)
    }

    fn name(&self) -> String {
        match self {
            Self::Currency(symbol) => format!("an amount in {symbol}"),
            Self::Percent => "a percentage".into(),
            Self::Date => "a date".into(),
        }
    }
}

fn currency(text: &str) -> Option<String> {
    let known = ["$", "€", "£", "¥", "USD", "EUR", "GBP", "JPY", "CHF"];
    known.contains(&text).then(|| text.to_string())
}

/// What one formula was found to do.
#[derive(Default)]
struct Hits {
    numbers: Vec<(CellRef, String, Vec<String>)>,
    empty: Vec<(CellRef, String, RangeRef)>,
    text: Vec<(CellRef, String, CellRef)>,
    units: Vec<(CellRef, String, (Unit, Unit))>,
    short: Vec<(CellRef, String, CellRef)>,
}

impl Audit<'_, '_> {
    pub(super) fn formulas(&mut self) {
        let model = self.model;
        let mut hits = Hits::default();
        let mut units = Units { model, known: HashMap::new(), ranges: HashMap::new() };
        for (at, formula) in model.graph.formulas() {
            let Ok(expr) = parse(&formula.text) else { continue };
            let pattern = self.pattern(at);
            let mut typed = Vec::new();
            // The room a check leaves for rounding is not a figure of the model.
            if model.role(at) != Some(Role::Check) {
                numbers(&expr, &formula.text, &mut typed);
            }
            if !typed.is_empty() {
                hits.numbers.push((at, pattern.clone(), typed));
            }
            if let Some(range) = empty(model, &expr, at) {
                hits.empty.push((at, pattern.clone(), range));
            }
            if let Some(cell) = left_out(model, &expr, at) {
                hits.short.push((at, pattern.clone(), cell));
            }
            // Where the text already gives an error, that finding says so.
            if error(model, at) != Some(ErrorCode::Value)
                && let Some(cell) = text_operands(model, &expr, at).first()
            {
                hits.text.push((at, pattern.clone(), *cell));
            }
            let mut mixed = None;
            units.of(&expr, at, &mut mixed);
            hits.units.extend(mixed.map(|mixed| (at, pattern, mixed)));
        }
        self.add_groups("hard-coded-number", hits.numbers, |_, _, typed| {
            let (is, it) = if typed.len() == 1 { ("is", "it") } else { ("are", "them") };
            format!(
                "{} {is} typed inside the formula. Put {it} in an input cell with a name and a source.",
                typed.join(" and ")
            )
        });
        self.add_groups("empty-reference", hits.empty, |model, _, range| {
            format!("It reads {}, which is empty.", model.graph.address(*range))
        });
        self.add_groups("text-reference", hits.text, |model, _, cell| {
            let holds = crate::model::plain(&model.value(*cell));
            format!(
                "It calculates with {}, which holds the text \"{holds}\".",
                model.graph.cell_address(*cell)
            )
        });
        self.add_groups("short-total", hits.short, |model, _, cell| {
            format!(
                "It leaves out {}, right after the cells it goes over. Take that in as well, if it belongs to them.",
                model.graph.cell_address(*cell)
            )
        });
        self.add_groups("mixed-units", hits.units, |_, _, (a, b)| {
            format!(
                "It adds or compares {} and {}. Convert one of them first, or correct its number format.",
                a.name(),
                b.name()
            )
        });
    }

    /// Numbers held as text, which sums over a range leave out without a word.
    pub(super) fn numbers_as_text(&mut self) {
        let rule = "text-reference";
        let model = self.model;
        let held = model.lines().filter(|(_, line)| {
            !matches!(line.role, Some(Role::Label | Role::Header))
                && matches!(&line.content, Content::Text(text) if is_number(text))
        });
        let held: Vec<CellRef> = held.map(|(at, _)| at).collect();
        if held.is_empty() || !self.runs(rule) {
            return;
        }
        // Each range that is added up, with the first formula that does.
        let mut summed: Vec<(RangeRef, CellRef)> = Vec::new();
        let mut known: HashSet<RangeRef> = HashSet::new();
        for (at, formula) in model.graph.formulas() {
            let Ok(expr) = parse(&formula.text) else { continue };
            expr.each(&mut |part| {
                let Kind::Call { name, args } = &part.kind else { return };
                // The others of these functions' ranges are only compared.
                let added = match name.as_str() {
                    "SUM" | "AVERAGE" | "MIN" | "MAX" | "PRODUCT" | "SUMPRODUCT" => &args[..],
                    "SUMIFS" | "AVERAGEIFS" => args.get(..1).unwrap_or_default(),
                    "SUMIF" | "AVERAGEIF" => match &args[..] {
                        [added, _] | [_, _, added] => std::slice::from_ref(added),
                        _ => return,
                    },
                    _ => return,
                };
                let ranges = added.iter().filter_map(|arg| model.graph.range(arg, at));
                let ranges = ranges.filter(|r| r.range.start != r.range.end);
                summed.extend(ranges.filter(|r| known.insert(*r)).map(|range| (range, at)));
            });
        }
        let mut hits = Vec::new();
        for at in held {
            let holds = |r: &RangeRef| r.sheet == at.sheet && r.range.contains(at.cell);
            let reader = summed.iter().find(|(range, _)| holds(range));
            hits.extend(reader.map(|(_, reader)| (at, format!("{reader:?}"), *reader)));
        }
        self.add_groups(rule, hits, |model, range, reader| {
            let one = range.range.start == range.range.end;
            let holds = if one { "It holds a number" } else { "They hold numbers" };
            let it = if one { "it" } else { "them" };
            format!(
                "{holds} as text, so {} leaves {it} out. Type {it} without quotes.",
                model.graph.cell_address(*reader)
            )
        });
    }
}

/// The numbers typed in a formula that look like figures of the model, as they are written there.
fn numbers(expr: &Expr, text: &str, found: &mut Vec<String>) {
    let mut add = |expr: &Expr, n: f64| {
        let written = text[expr.span.clone()].to_string();
        if n != 0.0 && n != 1.0 && !found.contains(&written) {
            found.push(written);
        }
    };
    let literal = |expr: &Expr| match expr.kind {
        Kind::Number(n) => Some(n),
        _ => None,
    };
    match &expr.kind {
        Kind::Number(n) => add(expr, *n),
        Kind::Percent(of) if literal(of).is_some() => {
            add(expr, literal(of).unwrap_or_default() / 100.0)
        }
        Kind::Binary(op @ (Op::Times | Op::Divide | Op::Power), a, b) => {
            let converts = |side: &Expr, is_right: bool| {
                literal(side).is_some_and(|n| match op {
                    Op::Power => is_right,
                    // Half of a sum is most often an average.
                    Op::Divide if is_right && n == 2.0 => true,
                    _ => CONVERSIONS.contains(&n),
                })
            };
            // Two typed numbers make a figure together, as in `1150*12`.
            let both = literal(a).is_some() && literal(b).is_some();
            for (side, is_right) in [(a, false), (b, true)] {
                if both || !converts(side, is_right) {
                    numbers(side, text, found);
                }
            }
        }
        Kind::Call { name, args } => {
            let of = |list: &[(&str, usize)]| list.iter().find(|o| o.0 == name).map(|o| o.1);
            let from = of(&OPTIONS).unwrap_or(usize::MAX);
            let first = of(&FIRST_OPTIONS).unwrap_or(0);
            for (i, arg) in args.iter().enumerate() {
                // The last year there is stands for a period without an end.
                if name == "DATE" && i == 0 && literal(arg) == Some(9_999.0) {
                    continue;
                }
                let is_option = i >= from || i < first;
                let is_plain = match &arg.kind {
                    Kind::Negative(n) => literal(n).is_some(),
                    _ => literal(arg).is_some(),
                };
                if !(is_option && is_plain) {
                    numbers(arg, text, found);
                }
            }
        }
        _ => expr.children().into_iter().for_each(|child| numbers(child, text, found)),
    }
}

/// The number between a list and the total under it, or beside it, that the total does not take in.
fn left_out(model: &Model, expr: &Expr, at: CellRef) -> Option<CellRef> {
    let reads = &model.graph.formula(at)?.reads;
    let mut found = None;
    expr.each(&mut |part| {
        let Kind::Call { name, args } = &part.kind else { return };
        if found.is_some() || !TOTALS.contains(&name.as_str()) {
            return;
        }
        for range in args.iter().filter_map(|arg| model.graph.range(arg, at)) {
            let CellRange { start, end } = range.range;
            let (row, col) = (at.cell.row, at.cell.col);
            let next = if start.col == end.col && col == end.col && row > end.row + 1 {
                CellPos::new(end.row + 1, col)
            } else if start.row == end.row && row == end.row && col > end.col + 1 {
                CellPos::new(row, end.col + 1)
            } else {
                continue;
            };
            let next = CellRef { sheet: range.sheet, cell: next };
            let holds =
                |read: &RangeRef| read.sheet == next.sheet && read.range.contains(next.cell);
            // A total of its own is no part of the list.
            let is_total = model.graph.formula(next).is_some_and(|own| {
                own.reads.iter().any(|read| read.range.range.start != read.range.range.end)
            });
            if start != end
                && range.sheet == at.sheet
                && !is_total
                && !reads.iter().any(|read| holds(&read.range))
                && matches!(model.value(next), CellValue::Number(_))
            {
                found = Some(next);
                return;
            }
        }
    });
    found
}

/// The first empty cell or range that a formula counts on.
fn empty(model: &Model, expr: &Expr, at: CellRef) -> Option<RangeRef> {
    let mut asked = Vec::new();
    expr.each(&mut |part| match &part.kind {
        Kind::Call { name, args } if ASKS_IF_EMPTY.contains(&name.as_str()) => {
            asked.extend(args.iter().filter_map(|arg| model.graph.range(arg, at)));
        }
        Kind::Binary(Op::Equal | Op::NotEqual, a, b) => {
            for (cell, other) in [(a, b), (b, a)] {
                if matches!(&other.kind, Kind::Text(text) if text.is_empty()) {
                    asked.extend(model.graph.range(cell, at));
                }
            }
        }
        _ => {}
    });
    let reads = &model.graph.formula(at)?.reads;
    let is_empty = |range: &RangeRef| {
        !asked.contains(range)
            && !model.graph.is_unknown(*range)
            && model.graph.filled(*range).next().is_none()
            // An array can fill cells that hold nothing of their own.
            && range.range.cells().take(1_000).all(|cell| {
                model.value(CellRef { sheet: range.sheet, cell }) == CellValue::Blank
            })
    };
    reads.iter().filter(|read| !read.place_only).map(|read| read.range).find(is_empty)
}

/// Works out the units of formulas from the number formats of the cells they read.
struct Units<'a, 'b> {
    model: &'a Model<'b>,
    /// By the name of the number format.
    known: HashMap<String, Option<Unit>>,
    /// The first units in each range, one of each.
    ranges: HashMap<RangeRef, Vec<Unit>>,
}

impl Units<'_, '_> {
    fn of_cell(&mut self, at: CellRef) -> Option<Unit> {
        if !matches!(self.model.value(at), CellValue::Number(_)) {
            return None;
        }
        let name = self.model.format_name(at);
        if let Some(unit) = self.known.get(name) {
            return unit.clone();
        }
        let unit = self.model.format_code(name).and_then(Unit::of);
        self.known.insert(name.to_string(), unit.clone());
        unit
    }

    /// The unit of a part, when its cells agree on one. The first two that do not go in `mixed`.
    fn of(&mut self, expr: &Expr, at: CellRef, mixed: &mut Option<(Unit, Unit)>) -> Option<Unit> {
        if let Some(cell) = one_cell(self.model, expr, at) {
            return self.of_cell(cell);
        }
        if let Some(range) = self.model.graph.range(expr, at) {
            if !self.ranges.contains_key(&range) {
                let mut units: Vec<Unit> = Vec::new();
                for cell in self.model.graph.filled(range).take(MOST_UNITS) {
                    units.extend(self.of_cell(cell).filter(|unit| !units.contains(unit)));
                }
                self.ranges.insert(range, units);
            }
            return together(&self.ranges[&range], mixed);
        }
        match &expr.kind {
            Kind::Binary(op, a, b) => {
                let units: Vec<Unit> =
                    [a, b].into_iter().filter_map(|e| self.of(e, at, mixed)).collect();
                match op {
                    Op::Plus | Op::Minus => {
                        let unit = together(&units, mixed)?;
                        // The days between two dates are no date, and `1 + 5%` is no percentage.
                        let is_plain = match unit {
                            Unit::Date => *op == Op::Minus && units.len() == 2,
                            Unit::Percent => units.len() == 1,
                            Unit::Currency(_) => false,
                        };
                        (!is_plain).then_some(unit)
                    }
                    op if op.is_comparison() => {
                        together(&units, mixed);
                        None
                    }
                    _ => None,
                }
            }
            Kind::Negative(e) | Kind::Positive(e) | Kind::Single(e) => self.of(e, at, mixed),
            Kind::Call { name, args } => {
                let units: Vec<Option<Unit>> =
                    args.iter().map(|arg| self.of(arg, at, mixed)).collect();
                match name.as_str() {
                    "SUM" | "MIN" | "MAX" | "AVERAGE" | "MEDIAN" => {
                        together(&units.into_iter().flatten().collect::<Vec<_>>(), mixed)
                    }
                    "ROUND" | "ROUNDUP" | "ROUNDDOWN" | "ABS" | "IFERROR" => {
                        units.into_iter().next()?
                    }
                    _ => None,
                }
            }
            _ => {
                expr.children().into_iter().for_each(|child| _ = self.of(child, at, mixed));
                None
            }
        }
    }
}

fn together(units: &[Unit], mixed: &mut Option<(Unit, Unit)>) -> Option<Unit> {
    let first = units.first()?;
    if let Some(other) = units.iter().find(|unit| *unit != first) {
        mixed.get_or_insert_with(|| (first.clone(), other.clone()));
        return None;
    }
    Some(first.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units_come_from_format_codes() {
        for (code, unit) in [
            ("$#,##0;($#,##0)", Some(Unit::Currency("$".into()))),
            ("#,##0 [$€-407]", Some(Unit::Currency("€".into()))),
            ("#,##0.0 \"EUR\"", Some(Unit::Currency("EUR".into()))),
            ("0.0%", Some(Unit::Percent)),
            ("[$-409]d mmm yyyy", Some(Unit::Date)),
            ("0.0\"x\"", None),
            ("0 \"days\"", None),
            ("[Red]#,##0_)", None),
            ("General", None),
            ("@", None),
        ] {
            assert_eq!(Unit::of(code), unit, "{code}");
        }
    }

    #[test]
    fn figures_are_told_from_digits_and_conversions() {
        for (formula, expected) in [
            ("=B2*1.05", vec!["1.05"]),
            ("=B2*(1+5%)", vec!["5%"]),
            ("=B2/12+B3*365", vec![]),
            ("=B2+12", vec!["12"]),
            ("=1150*12", vec!["1150", "12"]),
            ("=ROUND(B2*0.21,2)", vec!["0.21"]),
            ("=VLOOKUP(A1,B2:D9,3,FALSE)+B2^2", vec![]),
            ("=IF(B2>0.3,1,0)", vec!["0.3"]),
            ("=(B2+C2)/2", vec![]),
            ("=B2*2", vec!["2"]),
            ("=SUMPRODUCT(B2:B4,{0.5;0.3;0.2})", vec!["0.5", "0.3", "0.2"]),
            ("=DATE(YEAR(B2)+1,12,31)", vec![]),
            ("=B2*-3", vec!["3"]),
            ("=AGGREGATE(9,6,B2:B20)", vec![]),
        ] {
            let mut found = Vec::new();
            numbers(&parse(formula).unwrap(), formula, &mut found);
            assert_eq!(found, expected, "{formula}");
        }
    }
}
