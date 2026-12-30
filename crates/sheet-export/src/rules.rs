//! Data validation and conditional formats.
//!
//! Excel takes less in these rules than in a cell: no table references, no array constants, and
//! short formulas in a validation. A file that holds more has to be repaired, so such a rule is
//! refused, with the reason.

use rust_xlsxwriter as xl;
use sheet_model::files::{Comparison, IconSet, Op, Operand};
use sheet_model::{CellPos, Date};

use crate::book::{
    Book, Conditional, ConditionalRule, Line, ScaleAt, Sheet, Style, Validation, ValidationRule,
};
use crate::formula::{is_complete, is_word, quoted, stored};
use crate::xlsx::{ExportError, at0, changes, excel, number};

/// Excel's limit on a validation's formula, on the texts of a list joined with commas, and on its
/// message.
const LONGEST: usize = 255;

type Checked<T> = Result<T, &'static str>;

pub fn write(out: &mut xl::Worksheet, sheet: &Sheet, book: &Book) -> Result<(), ExportError> {
    let refused = |range: &dyn ToString, why| {
        let (sheet, range) = (sheet.name.clone(), range.to_string());
        ExportError::Rule { sheet, range, why }
    };
    for (i, one) in sheet.validation.iter().enumerate() {
        if sheet.validation[..i].iter().any(|other| other.range.overlaps(&one.range)) {
            return Err(refused(&one.range, "another validation covers some of its cells"));
        }
        let rule = validation(one, book).map_err(|why| refused(&one.range, why))?;
        let ((row, col), (last_row, last_col)) = (at0(one.range.start), at0(one.range.end));
        out.add_data_validation(row, col, last_row, last_col, &rule)?;
    }
    for one in &sheet.conditional {
        conditional(out, one, book).map_err(|why| refused(&one.range, why))??;
    }
    Ok(())
}

/// Why Excel cannot hold a validation, if it cannot.
pub fn check_validation(one: &Validation, book: &Book) -> Option<&'static str> {
    validation(one, book).err()
}

/// Why Excel cannot hold a conditional format, if it cannot.
pub fn check_conditional(one: &Conditional, book: &Book) -> Option<&'static str> {
    conditional(&mut xl::Worksheet::new(), one, book).err()
}

fn validation(one: &Validation, book: &Book) -> Checked<xl::DataValidation> {
    use xl::DataValidation as Rule;
    let at = one.range.start;
    let short = |formula: xl::Formula, text: &str| match text.encode_utf16().count() {
        0..=LONGEST => Ok(formula),
        _ => Err("Excel allows 255 characters in the formula of a validation"),
    };
    let formula = |text: &str| short(rule_formula(text, at, book)?, text);
    let compared = |when: &Comparison, date: bool| {
        compare(when, |operand| match operand {
            Operand::Number(n) => Ok(xl::Formula::new(number(*n))),
            Operand::Text(text) if text.starts_with('=') => formula(text),
            Operand::Text(text) => {
                let day = day(text).filter(|_| date);
                let n = day.or_else(|| text.trim().parse().ok().filter(|n: &f64| n.is_finite()));
                Ok(xl::Formula::new(number(n.ok_or("it compares with a text")?)))
            }
        })
    };
    let rule = match &one.rule {
        ValidationRule::List(texts) => {
            if texts.iter().any(|text| text.contains(',')) {
                return Err("a list in Excel cannot hold a choice with a comma in it");
            }
            let too_long = |_| "Excel allows 255 characters in a list of choices";
            Rule::new().allow_list_strings(texts).map_err(too_long)?
        }
        ValidationRule::Source(source) => Rule::new().allow_list_formula(formula(source)?),
        ValidationRule::Integer(when) => {
            Rule::new().allow_whole_number_formula(validated(compared(when, false)?))
        }
        ValidationRule::Decimal(when) => {
            Rule::new().allow_decimal_number_formula(validated(compared(when, false)?))
        }
        ValidationRule::Date(when) => {
            Rule::new().allow_date_formula(validated(compared(when, true)?))
        }
        ValidationRule::TextLength(when) => {
            Rule::new().allow_text_length_formula(validated(compared(when, false)?))
        }
        ValidationRule::Formula(text) => Rule::new().allow_custom(formula(text)?),
    };
    let rule = rule.ignore_blank(one.allow_blank);
    match &one.message {
        Some(message) => {
            let too_long = |_| "Excel allows 255 characters in its message";
            rule.set_error_message(message).map_err(too_long)
        }
        None => Ok(rule),
    }
}

fn conditional(
    out: &mut xl::Worksheet,
    one: &Conditional,
    book: &Book,
) -> Checked<Result<(), xl::XlsxError>> {
    let ((row, col), (last_row, last_col)) = (at0(one.range.start), at0(one.range.end));
    let at = one.range.start;
    if let ConditionalRule::ColorScale(stops) = &one.rule {
        check_stops(stops)?;
    }
    let added = match &one.rule {
        ConditionalRule::Cell(when, style) => {
            let rule = compare(when, |operand| {
                Ok(match operand {
                    Operand::Number(n) => xl::Formula::new(number(*n)).into(),
                    Operand::Text(text) if text.starts_with('=') => {
                        rule_formula(text, at, book)?.into()
                    }
                    // A date typed without quotes is a date everywhere in a workbook.
                    Operand::Text(text) if let Some(day) = day(text) => {
                        xl::Formula::new(number(day)).into()
                    }
                    Operand::Text(text) if text.encode_utf16().count() > LONGEST => {
                        return Err("Excel allows 255 characters in a text");
                    }
                    Operand::Text(text) => {
                        excel(&format!("\"{}\"", text.replace('"', "\"\""))).into()
                    }
                })
            })?;
            let rule = xl::ConditionalFormatCell::new().set_rule(formatted(rule));
            let rule = rule.set_format(changes(&thin(style)));
            out.add_conditional_format(row, col, last_row, last_col, &rule)
        }
        ConditionalRule::Formula(text, style) => {
            let rule = xl::ConditionalFormatFormula::new().set_rule(rule_formula(text, at, book)?);
            let rule = rule.set_format(changes(&thin(style)));
            out.add_conditional_format(row, col, last_row, last_col, &rule)
        }
        ConditionalRule::ColorScale(stops) => match stops[..] {
            [(low, low_color), (high, high_color)] => {
                let ((low, low_at), (high, high_at)) = (stop(low), stop(high));
                let rule = xl::ConditionalFormat2ColorScale::new()
                    .set_minimum(low, low_at)
                    .set_minimum_color(low_color)
                    .set_maximum(high, high_at)
                    .set_maximum_color(high_color);
                out.add_conditional_format(row, col, last_row, last_col, &rule)
            }
            [(low, low_color), (middle, middle_color), (high, high_color)] => {
                let ((low, low_at), (high, high_at)) = (stop(low), stop(high));
                let (middle, middle_at) = stop(middle);
                let rule = xl::ConditionalFormat3ColorScale::new()
                    .set_minimum(low, low_at)
                    .set_minimum_color(low_color)
                    .set_midpoint(middle, middle_at)
                    .set_midpoint_color(middle_color)
                    .set_maximum(high, high_at)
                    .set_maximum_color(high_color);
                out.add_conditional_format(row, col, last_row, last_col, &rule)
            }
            _ => return Err("a color scale has two or three colors"),
        },
        ConditionalRule::DataBar(color) => {
            let rule = xl::ConditionalFormatDataBar::new().set_fill_color(*color);
            let rule = rule.set_solid_fill(true).set_border_off(true);
            out.add_conditional_format(row, col, last_row, last_col, &rule)
        }
        ConditionalRule::Icons { set, reverse } => {
            let icons = match set {
                IconSet::Arrows3 => xl::ConditionalFormatIconType::ThreeArrows,
                IconSet::Arrows5 => xl::ConditionalFormatIconType::FiveArrows,
                IconSet::Lights3 => xl::ConditionalFormatIconType::ThreeTrafficLights,
                IconSet::Signs3 => xl::ConditionalFormatIconType::ThreeSigns,
                IconSet::Flags3 => xl::ConditionalFormatIconType::ThreeFlags,
                IconSet::Ratings5 => xl::ConditionalFormatIconType::FiveHistograms,
            };
            let rule = xl::ConditionalFormatIconSet::new().set_icon_type(icons);
            let rule = rule.reverse_icons(*reverse);
            out.add_conditional_format(row, col, last_row, last_col, &rule)
        }
    };
    Ok(added.map(|_| ()))
}

fn check_stops(stops: &[(ScaleAt, u32)]) -> Checked<()> {
    let is_percentile = |at| matches!(at, ScaleAt::Percentile(n) if !(0.0..=100.0).contains(&n));
    if stops.iter().any(|(at, _)| is_percentile(*at)) {
        return Err("a percentile is from 0 to 100");
    }
    match stops {
        [(ScaleAt::Highest, _), ..] | [.., (ScaleAt::Lowest, _)] => {
            Err("a color scale runs from the lowest value to the highest")
        }
        [_, (ScaleAt::Lowest | ScaleAt::Highest, _), _] => {
            Err("the middle color of a scale needs a number or a percentile")
        }
        [_, _] | [_, _, _] => Ok(()),
        _ => Err("a color scale has two or three colors"),
    }
}

fn stop(at: ScaleAt) -> (xl::ConditionalFormatType, f64) {
    match at {
        ScaleAt::Lowest => (xl::ConditionalFormatType::Lowest, 0.0),
        ScaleAt::Highest => (xl::ConditionalFormatType::Highest, 0.0),
        ScaleAt::Number(n) => (xl::ConditionalFormatType::Number, n),
        ScaleAt::Percentile(n) => (xl::ConditionalFormatType::Percentile, n),
    }
}

/// A style as a rule can change it. Excel draws only thin lines there.
fn thin(style: &Style) -> Style {
    let mut style = style.clone();
    let border = &mut style.border;
    for side in [&mut border.top, &mut border.right, &mut border.bottom, &mut border.left] {
        if let Some((line @ (Line::Medium | Line::Thick | Line::Double), _)) = side {
            *line = Line::Thin;
        }
    }
    style
}

/// A comparison with its operands ready for the file. Both kinds of rule have the same ones, and the
/// writer below us has a type for each.
struct Compared<T> {
    op: Op,
    value: T,
    to: Option<T>,
}

fn compare<T>(when: &Comparison, read: impl Fn(&Operand) -> Checked<T>) -> Checked<Compared<T>> {
    let to = when.to.as_ref().map(&read).transpose()?;
    if to.is_none() && matches!(when.op, Op::Between | Op::NotBetween) {
        return Err("it needs an upper end");
    }
    Ok(Compared { op: when.op, value: read(&when.value)?, to })
}

macro_rules! compared {
    ($name:ident, $value:ty, $rule:ident) => {
        fn $name(when: Compared<$value>) -> xl::$rule<$value> {
            let Compared { op, value, to } = when;
            match (op, to) {
                (Op::Between, Some(to)) => xl::$rule::Between(value, to),
                (Op::NotBetween, Some(to)) => xl::$rule::NotBetween(value, to),
                (Op::Equal | Op::Between, _) => xl::$rule::EqualTo(value),
                (Op::NotEqual | Op::NotBetween, _) => xl::$rule::NotEqualTo(value),
                (Op::Greater, _) => xl::$rule::GreaterThan(value),
                (Op::Less, _) => xl::$rule::LessThan(value),
                (Op::GreaterOrEqual, _) => xl::$rule::GreaterThanOrEqualTo(value),
                (Op::LessOrEqual, _) => xl::$rule::LessThanOrEqualTo(value),
            }
        }
    };
}
compared!(validated, xl::Formula, DataValidationRule);
compared!(formatted, xl::ConditionalFormatValue, ConditionalFormatCellRule);

/// The day number of a date such as `2026-12-31`.
fn day(text: &str) -> Option<f64> {
    text.parse().ok().map(Date::serial)
}

/// A rule's formula as Excel stores it.
fn rule_formula(text: &str, at: CellPos, book: &Book) -> Checked<xl::Formula> {
    let text = stored(text, at, &[]).map_err(|_| "its formula cannot be stored")?;
    if !is_complete(&text) {
        return Err("its formula is not finished");
    }
    let mut rest = &text[..];
    while let Some(c) = rest.chars().next() {
        let end = match c {
            '"' | '\'' => quoted(rest),
            '[' => return Err("Excel does not allow table columns in such a rule"),
            '{' => return Err("Excel does not allow array constants in such a rule"),
            c if is_word(c) => rest.find(|c| !is_word(c)).unwrap_or(rest.len()),
            c => c.len_utf8(),
        };
        let (word, after) = rest.split_at(end);
        let mut tables = book.sheets.iter().flat_map(|sheet| &sheet.tables);
        if !after.starts_with('(') && tables.any(|t| t.name.to_lowercase() == word.to_lowercase()) {
            return Err("Excel does not allow tables in such a rule");
        }
        rest = after;
    }
    Ok(excel(&text))
}
