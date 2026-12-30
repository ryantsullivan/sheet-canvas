//! Data validation and conditional formats.

use std::collections::BTreeSet;

use sheet_model::address::col_name;
use sheet_model::files::{
    Comparison, Conditional, ConditionalRule, IconSet, Item, Op, Operand, Stop, StopAt, StopEnd,
    Validation, ValidationRule,
};
use sheet_model::formula::shift;
use sheet_model::{CellPos, CellRange, Color, Date};

use crate::formula::{At, Names, is_outside, typed};
use crate::looks::Looks;
use crate::xml::Node;

/// The rules of a sheet, and why some did not come along, each with where it was.
#[derive(Debug, Default)]
pub struct Rules {
    pub validation: Vec<Item<Validation>>,
    pub conditional: Vec<Item<Conditional>>,
    pub left_validation: Vec<String>,
    pub left_conditional: Vec<String>,
    /// Where a rule kept later ones from its cells, which all rules reach here.
    pub stops: Vec<String>,
}

struct Reader<'a> {
    sheet: usize,
    names: &'a Names,
    from_1904: bool,
    /// Whether a range has days in it, which move when the file counts from 1904.
    has_days: &'a dyn Fn(&CellRange) -> bool,
}

pub fn read(
    parts: &[Node],
    sheet: usize,
    names: &Names,
    looks: &mut Looks,
    from_1904: bool,
    has_days: &dyn Fn(&CellRange) -> bool,
    boxes: &BTreeSet<CellPos>,
) -> Rules {
    let reader = Reader { sheet, names, from_1904, has_days };
    let mut out = Rules::default();
    let mut rules: Vec<(u32, Vec<CellRange>, &Node)> = Vec::new();
    let mut found = Vec::new();
    for part in parts {
        part.each(&mut |node| match node.name.as_str() {
            "dataValidation" => found.push(node),
            "conditionalFormatting" => {
                let ranges = ranges(node);
                for rule in node.all("cfRule") {
                    // A data bar says there what older versions of Excel could not read.
                    let is_more = rule.attr("priority").is_none();
                    if !is_more {
                        rules.push((rule.whole("priority").unwrap_or(0), ranges.clone(), rule));
                    }
                }
            }
            _ => {}
        });
    }
    for node in found {
        match reader.validation(node) {
            Some(rules) => out.validation.extend(rules.into_iter().map(Item::Known)),
            None => out.left_validation.push(place(&ranges(node))),
        }
    }
    out.validation.extend(checkboxes(boxes).into_iter().map(Item::Known));
    // Lower numbers come first, and win.
    rules.sort_by_key(|(priority, ..)| *priority);
    for (i, (_, ranges, node)) in rules.iter().enumerate() {
        let meets = |other: &[CellRange]| {
            other.iter().any(|b| {
                ranges.iter().any(|a| {
                    a.start.row <= b.end.row
                        && b.start.row <= a.end.row
                        && a.start.col <= b.end.col
                        && b.start.col <= a.end.col
                })
            })
        };
        if node.is_on("stopIfTrue") && rules[i + 1..].iter().any(|(_, other, _)| meets(other)) {
            out.stops.push(place(ranges));
        }
        if paints_choice(node, ranges, looks, &mut out.validation) {
            continue;
        }
        match reader.conditional(node, ranges, looks) {
            Some(rules) => out.conditional.extend(rules.into_iter().map(Item::Known)),
            None => out.left_conditional.push(place(ranges)),
        }
    }
    out
}

/// The cells with a box to tick, as one range for those under each other.
fn checkboxes(cells: &BTreeSet<CellPos>) -> Vec<Validation> {
    let mut by_column: Vec<CellPos> = cells.iter().copied().collect();
    by_column.sort_by_key(|at| (at.col, at.row));
    let mut runs: Vec<CellRange> = Vec::new();
    for at in by_column {
        match runs.last_mut() {
            Some(run) if run.end.col == at.col && run.end.row + 1 == at.row => run.end = at,
            _ => runs.push(CellRange::cell(at)),
        }
    }
    let made = runs.into_iter().map(|range| Validation {
        range,
        rule: ValidationRule::Checkbox {},
        message: None,
        allow_blank: None,
        other: Default::default(),
    });
    made.collect()
}

/// Takes a rule that only gives a choice of a list one of our colors into the list, as it was before the
/// export. False for any other rule.
fn paints_choice(
    node: &Node,
    ranges: &[CellRange],
    looks: &Looks,
    lists: &mut [Item<Validation>],
) -> bool {
    let [range] = ranges else { return false };
    let Some(text) = stored(node, "formula") else { return false };
    let text = match node.attr("type") {
        Some("cellIs") if node.attr("operator") == Some("equal") => match quoted(text) {
            Some(text) => text,
            None if text.parse::<f64>().is_ok() => text.to_string(),
            None => return false,
        },
        // An empty cell equals 0 in Excel, so the export says it this way.
        Some("expression") if text == format!("AND({0}=0,{0}<>\"\")", range.start) => "0".into(),
        _ => return false,
    };
    let Some(hue) = looks.hue(node) else { return false };
    for list in lists {
        if let Item::Known(Validation { range: own, rule, .. }) = list
            && own == range
            && let ValidationRule::List { values, colors, .. } = rule
        {
            let number = text.parse::<f64>().ok();
            let is_same = |value: &&Operand| match value {
                Operand::Number(n) => number == Some(*n),
                Operand::Text(own) => {
                    let day = own.parse::<Date>().map(|day| day.serial()).ok();
                    own.to_lowercase() == text.to_lowercase()
                        || number.is_some() && number == day.or_else(|| own.parse().ok())
                }
            };
            // Under the choice as the list has it.
            let text = match values.as_ref().map(|values| values.iter().find(is_same)) {
                Some(None) => return false,
                Some(Some(Operand::Text(own))) => own.clone(),
                _ => text,
            };
            colors.entry(text).or_insert(hue);
            return true;
        }
    }
    false
}

fn place(ranges: &[CellRange]) -> String {
    ranges.first().map(CellRange::to_string).unwrap_or_default()
}

fn ranges(node: &Node) -> Vec<CellRange> {
    let listed = node.attr("sqref").or_else(|| node.child("sqref").map(|own| own.text.as_str()));
    let read = listed.unwrap_or_default().split_whitespace();
    read.filter_map(|range| range.parse().ok()).collect()
}

/// The cell that the formulas of a rule are written for: the first row and column of all its ranges.
fn corner(ranges: &[CellRange]) -> Option<CellPos> {
    let row = ranges.iter().map(|range| range.start.row).min()?;
    Some(CellPos::new(row, ranges.iter().map(|range| range.start.col).min()?))
}

fn compared(name: Option<&str>) -> Option<Op> {
    Some(match name.unwrap_or("between") {
        "between" => Op::Between,
        "notBetween" => Op::NotBetween,
        "equal" => Op::Equal,
        "notEqual" => Op::NotEqual,
        "greaterThan" => Op::Greater,
        "lessThan" => Op::Less,
        "greaterThanOrEqual" => Op::GreaterOrEqual,
        "lessThanOrEqual" => Op::LessOrEqual,
        _ => return None,
    })
}

/// A formula of a rule as text, whichever of its two places it is in.
fn stored<'a>(node: &'a Node, name: &str) -> Option<&'a str> {
    let own = node.child(name)?;
    let text = own.child("f").map_or(own.text.as_str(), |f| f.text.as_str()).trim();
    (!text.is_empty()).then_some(text)
}

/// The text of a formula that is only a text, such as `"Late"`.
fn quoted(text: &str) -> Option<String> {
    let inside = text.strip_prefix('"')?.strip_suffix('"')?;
    let plain = inside.replace("\"\"", "\u{0}");
    (!plain.contains('"')).then(|| plain.replace('\u{0}', "\""))
}

impl Reader<'_> {
    /// A stored formula as typed, for the first cell of one of the rule's ranges.
    fn formula(&self, text: &str, from: CellPos, to: CellPos) -> Option<String> {
        if is_outside(text) || text.contains("#REF!") {
            return None;
        }
        let at = At { sheet: Some(self.sheet), table: None, array: true };
        let by = |to: u32, from: u32| i64::from(to) - i64::from(from);
        Some(shift(&typed(text, at, self.names), by(to.row, from.row), by(to.col, from.col)))
    }

    fn comparison(
        &self,
        op: Op,
        [value, to]: [Option<&str>; 2],
        from: CellPos,
        at: CellPos,
        is_date: bool,
        is_moved: bool,
    ) -> Option<Comparison> {
        let operand = |text: &str| {
            if let Ok(n) = text.parse::<f64>() {
                let n = if is_moved { n + 1462.0 } else { n };
                let day = Date::from_serial(n).filter(|day| is_date && day.serial() == n);
                return Some(day.map_or(Operand::Number(n), |day| Operand::Text(day.to_string())));
            }
            match quoted(text) {
                // A text that reads as something else stays a formula.
                Some(own) if !own.starts_with('=') && own.parse::<Date>().is_err() => {
                    Some(Operand::Text(own))
                }
                _ => self.formula(text, from, at).map(Operand::Text),
            }
        };
        let to = match op {
            Op::Between | Op::NotBetween => Some(operand(to?)?),
            _ => None,
        };
        Some(Comparison { op, value: operand(value?)?, to })
    }

    /// The rule for each of its ranges. Empty for one that keeps nothing out.
    fn validation(&self, node: &Node) -> Option<Vec<Validation>> {
        let ranges = ranges(node);
        let from = corner(&ranges)?;
        let kind = node.attr("type").unwrap_or("none");
        // Without its message, a rule lets everything pass. A list still offers its choices.
        if kind == "none" || kind != "list" && !node.is_on("showErrorMessage") {
            return Some(Vec::new());
        }
        let one = |range: &CellRange| {
            let formulas = [stored(node, "formula1"), stored(node, "formula2")];
            let when = |is_date| {
                let op = compared(node.attr("operator"))?;
                self.comparison(op, formulas, from, range.start, is_date, is_date && self.from_1904)
            };
            let rule = match kind {
                "list" => self.list(formulas[0]?, from, range.start)?,
                "whole" => ValidationRule::Integer(when(false)?),
                // A time is a part of a day.
                "decimal" | "time" => ValidationRule::Decimal(when(false)?),
                "date" => ValidationRule::Date(when(true)?),
                "textLength" => ValidationRule::TextLength(when(false)?),
                "custom" => ValidationRule::Formula {
                    formula: self.formula(formulas[0]?, from, range.start)?,
                },
                _ => return None,
            };
            let message = node.attr("error").or_else(|| node.attr("prompt"));
            Some(Validation {
                range: *range,
                rule,
                message: message.map(crate::xml::unescaped).filter(|text| !text.is_empty()),
                allow_blank: (!node.is_on("allowBlank")).then_some(false),
                other: Default::default(),
            })
        };
        ranges.iter().map(one).collect()
    }

    fn list(&self, text: &str, from: CellPos, at: CellPos) -> Option<ValidationRule> {
        if let Some(own) = quoted(text) {
            let value = |text: &str| match text.parse::<f64>() {
                Ok(n) if n.is_finite() && n.to_string() == text => Operand::Number(n),
                _ => Operand::Text(text.to_string()),
            };
            let values = own.split(',').map(|text| value(text.trim())).collect();
            return Some(ValidationRule::List {
                values: Some(values),
                source: None,
                colors: Default::default(),
            });
        }
        let formula = self.formula(text, from, at)?;
        let bare = formula.trim_start_matches('=');
        // A range or a name is written as one, anything else as the formula that gives the cells.
        let is_plain = !bare.contains(['(', '{', '"', '&']);
        let source = if is_plain { bare.to_string() } else { formula };
        Some(ValidationRule::List {
            values: None,
            source: Some(source),
            colors: Default::default(),
        })
    }

    fn conditional(
        &self,
        node: &Node,
        ranges: &[CellRange],
        looks: &mut Looks,
    ) -> Option<Vec<Conditional>> {
        let from = corner(ranges)?;
        let kind = node.attr("type")?;
        let made = |range: &CellRange, rule| Conditional {
            range: *range,
            rule,
            other: Default::default(),
        };
        // These look at all their cells together, so cells in several places cannot be split.
        if let Some(rule) = shown(node, kind, looks) {
            let [range] = ranges else { return None };
            return Some(vec![made(range, rule?)]);
        }
        let style = looks.rule(node)?;
        let one = |range: &CellRange| {
            let at = range.start;
            let is_formula = |own: &&Node| matches!(own.name.as_str(), "formula" | "f");
            let mut formulas = node.children.iter().filter(is_formula).map(|own| own.text.trim());
            let both = [formulas.next(), formulas.next()];
            if kind == "cellIs" {
                let op = compared(node.attr("operator"))?;
                let is_moved = self.from_1904 && (self.has_days)(range);
                let when = self.comparison(op, both, from, at, false, is_moved)?;
                return Some(made(range, ConditionalRule::Cell { when, style: style.clone() }));
            }
            let formula = match written(node, kind, ranges, at) {
                Some(formula) => formula?,
                None => self.formula(both[0]?, from, at)?,
            };
            Some(made(range, ConditionalRule::Formula { formula, style: style.clone() }))
        };
        ranges.iter().map(one).collect()
    }
}

/// The formula of a rule that has one here but not in the file, for the first cell of a range. It is
/// written the way the page writes it, so the panel shows it as the choice it was. The outer option is
/// none for a rule that brings its own formula.
fn written(node: &Node, kind: &str, ranges: &[CellRange], at: CellPos) -> Option<Option<String>> {
    let fixed = |range: &CellRange| {
        let CellRange { start, end } = range;
        let (first, last) = (col_name(start.col), col_name(end.col));
        format!("${first}${}:${last}${}", start.row, end.row)
    };
    let all: Vec<String> = ranges.iter().map(fixed).collect();
    let whole = match &all[..] {
        [one] => Some(one.as_str()),
        _ => None,
    };
    let counted =
        || all.iter().map(|range| format!("COUNTIF({range},{at})")).collect::<Vec<_>>().join("+");
    Some(match kind {
        "containsText" => {
            let text = node.attr("text")?.replace('"', "\"\"");
            Some(format!("=ISNUMBER(SEARCH(\"{text}\",{at}))"))
        }
        "duplicateValues" => Some(format!("=AND({at}<>\"\",{}>1)", counted())),
        "uniqueValues" => Some(format!("=AND({at}<>\"\",{}=1)", counted())),
        "top10" => whole.and_then(|all| {
            let rank = node.whole("rank")?;
            let count = match node.is_on("percent") {
                true => format!("MAX(1,INT(COUNT({all})*{rank}/100))"),
                false => rank.to_string(),
            };
            let (op, nth) = if node.is_on("bottom") { ("<=", "SMALL") } else { (">=", "LARGE") };
            let edge = format!("{nth}({all},MIN({count},COUNT({all})))");
            Some(format!("=AND(ISNUMBER({at}),{at}{op}{edge})"))
        }),
        "aboveAverage" => whole.filter(|_| node.attr("stdDev").is_none()).map(|all| {
            let side = if node.flag("aboveAverage") == Some(false) { "<" } else { ">" };
            let equal = if node.is_on("equalAverage") { "=" } else { "" };
            format!("=AND(ISNUMBER({at}),{at}{side}{equal}AVERAGE({all}))")
        }),
        _ => return None,
    })
}

/// A rule that marks every number: a colour scale, data bars or icons. The outer option is none for
/// any other rule, and the inner one for a rule of these that cannot be shown.
fn shown(node: &Node, kind: &str, looks: &Looks) -> Option<Option<ConditionalRule>> {
    let ends = |own: &Node| -> Vec<(String, Option<f64>)> {
        let end = |at: &Node| {
            let number = at.number("val").or_else(|| stored(at, "f")?.parse().ok());
            (at.attr("type").unwrap_or_default().to_string(), number)
        };
        own.all("cfvo").map(end).collect()
    };
    let color = |own: &Node| looks.colors().color(own);
    Some(match kind {
        "colorScale" => node.child("colorScale").and_then(|own| {
            let stop = |((kind, n), color): ((String, Option<f64>), &Node)| {
                let at = match (kind.as_str(), n) {
                    ("min", _) => StopAt::End(StopEnd::Min),
                    ("max", _) => StopAt::End(StopEnd::Max),
                    ("percent", Some(0.0)) => StopAt::End(StopEnd::Min),
                    ("percent", Some(100.0)) => StopAt::End(StopEnd::Max),
                    ("num", Some(n)) => StopAt::Number(n),
                    ("percentile", Some(percentile)) => {
                        StopAt::Percentile { percentile, other: Default::default() }
                    }
                    _ => return None,
                };
                let color = looks.colors().color(color)?;
                Some(Stop { at, color, other: Default::default() })
            };
            let stops: Option<Vec<Stop>> =
                ends(own).into_iter().zip(own.all("color")).map(stop).collect();
            let stops = stops.filter(|stops| matches!(stops.len(), 2 | 3))?;
            Some(ConditionalRule::ColorScale { stops })
        }),
        "dataBar" => node.child("dataBar").map(|own| {
            let color = own.child("color").and_then(color);
            ConditionalRule::DataBar { color: color.unwrap_or_else(|| Color::token("accent")) }
        }),
        "iconSet" => node.child("iconSet").and_then(|own| {
            let set = match own.attr("iconSet").unwrap_or("3TrafficLights1") {
                "3Arrows" => IconSet::Arrows3,
                "5Arrows" => IconSet::Arrows5,
                "3TrafficLights1" | "3TrafficLights2" => IconSet::Lights3,
                "3Signs" => IconSet::Signs3,
                "3Flags" => IconSet::Flags3,
                "5Rating" => IconSet::Ratings5,
                _ => return None,
            };
            let usual: &[f64] = match set {
                IconSet::Arrows5 | IconSet::Ratings5 => &[0.0, 20.0, 40.0, 60.0, 80.0],
                _ => &[0.0, 33.0, 67.0],
            };
            let ends = ends(own);
            let is_usual = ends.len() == usual.len()
                && ends.iter().zip(usual).all(|((kind, n), usual)| {
                    kind == "percent" && n.is_some_and(|n| (n - usual).abs() < 1.0)
                });
            is_usual.then(|| ConditionalRule::Icons { set, reverse: own.is_on("reverse") })
        }),
        _ => return None,
    })
}
