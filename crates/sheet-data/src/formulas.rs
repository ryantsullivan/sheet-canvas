//! A pivot as ordinary formulas over the table it reads, for a file that has no pivot of its own.
//!
//! The rows and columns stay as they are now, and every number is worked out from the table. Where a
//! formula could not give the pivot's number, there is none and the caller keeps the value. Excel
//! compares criteria in ways of its own, so the caller calculates the formulas once and compares.

use sheet_model::address::col_name;
use sheet_model::files::{Aggregate, Op, Period};
use sheet_model::{CellPos, CellValue, Date};

use crate::grid::Grid;
use crate::pivot::{Field, Filter, Keys, Plan, period};

/// The longest text Excel compares with, and the longest formula it takes.
const LONGEST_CRITERION: usize = 255;
const LONGEST_FORMULA: usize = 8_192;
/// The pairs of a range and a criterion that a function takes, less the one that a count adds.
const MOST_CRITERIA: usize = 126;
/// The combinations of listed filter values that are added up in one formula.
const MOST_ALTERNATIVES: usize = 12;

/// Pairs of a column and what it has to match, as a function such as `COUNTIFS` takes them.
type Criteria = Vec<String>;

/// The formulas of a pivot's cells, row by row as in its grid, without the header row. None where the
/// cell keeps its value: the labels, a crossing that is empty, and what no formula can give.
pub struct Formulas {
    pub cells: Vec<Vec<Option<String>>>,
    /// The headers of the columns in which a number stays a value.
    pub fixed: Vec<String>,
    /// The columns with cells that are empty, such as the least of no numbers. They have no formula,
    /// which would show 0 there.
    pub empty: Vec<String>,
}

/// `table` is the name of the table with the rows and `columns` its columns. `at` is where the pivot's
/// header row starts.
pub fn formulas(
    plan: &Plan,
    keys: &Keys,
    grid: &Grid,
    table: &str,
    columns: &[String],
    at: CellPos,
) -> Formulas {
    let writer = Writer { plan, table, any: columns.first().map_or("", String::as_str) };
    let filters = writer.filters();
    let across: Vec<Option<Criteria>> = (keys.columns.iter())
        .map(|key| writer.group(&plan.columns, key, None))
        .chain((plan.totals && !plan.columns.is_empty()).then(|| Some(Vec::new())))
        .collect();

    let mut fixed = vec![false; grid.columns.len()];
    let mut empty = fixed.clone();
    let mut cells: Vec<Vec<Option<String>>> = Vec::with_capacity(grid.rows.len());
    for (i, row) in grid.rows.iter().enumerate() {
        let line = at.row + 1 + i as u32;
        // After the groups come the rest of them, if some were left out, and then the total.
        let group = keys.rows.get(i);
        let is_rest = group.is_none() && keys.rest && i == keys.rows.len();
        let down = match group {
            Some(key) => writer.group(&plan.rows, key, Some((line, at.col))),
            None => Some(Vec::new()),
        };
        let formula = |place: usize| {
            let measure = place % plan.values.len();
            let criteria = [down.as_ref()?.as_slice(), across[place / plan.values.len()].as_ref()?];
            let alternatives: Vec<Criteria> = (filters.as_ref()?.iter())
                .map(|filter| [criteria[0], criteria[1], filter].concat())
                .collect();
            if alternatives.iter().any(|criteria| criteria.len() > MOST_CRITERIA) {
                return None;
            }
            let formula = writer.measure(measure, &alternatives, filters.as_ref()?)?;
            if !is_rest {
                return Some(format!("={formula}"));
            }
            // What is left once the groups above are taken away. Only sums add up that way.
            let how = plan.values[measure].how;
            let adds_up = matches!(how, Aggregate::Sum | Aggregate::Count | Aggregate::Share);
            // Nor can they be taken away live where one of them is a fixed number.
            let is_live = |row: &Vec<Option<String>>| row[grid.labels + place].is_some();
            let adds_up = adds_up && cells.iter().all(is_live);
            let col = col_name(at.col + (grid.labels + place) as u32);
            adds_up.then(|| format!("={formula}-SUM({col}{}:{col}{})", at.row + 1, line - 1))
        };
        let each = row.iter().enumerate().map(|(at, value)| {
            if at < grid.labels {
                return None;
            }
            if *value == CellValue::Blank {
                empty[at] = true;
                return None;
            }
            let formula =
                formula(at - grid.labels).filter(|f| f.encode_utf16().count() <= LONGEST_FORMULA);
            fixed[at] |= formula.is_none();
            formula
        });
        cells.push(each.collect());
    }
    let named = |which: Vec<bool>| {
        let all = grid.columns.iter().zip(which).filter(|(_, is_one)| *is_one);
        all.map(|(name, _)| name.clone()).collect()
    };
    Formulas { cells, fixed: named(fixed), empty: named(empty) }
}

struct Writer<'a> {
    plan: &'a Plan,
    table: &'a str,
    /// A column to count rows by.
    any: &'a str,
}

impl Writer<'_> {
    fn named(&self, column: &str) -> String {
        let mut name = String::new();
        for c in column.chars() {
            if matches!(c, '[' | ']' | '#' | '\'' | '@') {
                name.push('\'');
            }
            name.push(c);
        }
        let is_plain = |c: char| c.is_alphanumeric() || matches!(c, ' ' | '_');
        match column.chars().all(is_plain) && column.trim() == column {
            true => format!("{}[{name}]", self.table),
            false => format!("{}[[{name}]]", self.table),
        }
    }

    fn column(&self, at: usize) -> String {
        self.named(&self.plan.reads[at])
    }

    /// What a row has to match to be in a group. `cells` is where the group's labels are: a row, and
    /// the column of the first.
    fn group(
        &self,
        fields: &[Field],
        key: &[CellValue],
        cells: Option<(u32, u32)>,
    ) -> Option<Criteria> {
        let mut out = Vec::new();
        for ((i, field), key) in (0..).zip(fields).zip(key) {
            let column = self.column(field.column);
            let cell = cells.map(|(row, col)| format!("${}{row}", col_name(col + i)));
            let mut one = |criterion: String| out.push(format!("{column},{criterion}"));
            let (CellValue::Number(n), Some(by)) = (key, field.by) else {
                one(match cell.filter(|_| reads_plainly(key)) {
                    Some(cell) => cell,
                    None => criterion("=", key)?,
                });
                continue;
            };
            // The label of a year is its number, and that of a quarter is a text.
            let start = match by {
                Period::Year => Date::from_ymd(*n as u32, 1, 1)?.serial(),
                _ => *n,
            };
            let next = match by {
                Period::Day => start + 1.0,
                Period::Week => start + 7.0,
                Period::Month => period(start + 31.0, by)?,
                Period::Quarter => period(start + 95.0, by)?,
                Period::Year => Date::from_ymd(*n as u32 + 1, 1, 1)?.serial(),
            };
            let (from, to) = match (&cell, by) {
                (Some(cell), Period::Day) => (cell.clone(), format!("{cell}+1")),
                (Some(cell), Period::Week) => (cell.clone(), format!("{cell}+7")),
                (Some(cell), Period::Month) => (cell.clone(), format!("EDATE({cell},1)")),
                (Some(cell), Period::Year) => {
                    (format!("DATE({cell},1,1)"), format!("DATE({cell}+1,1,1)"))
                }
                _ => (date(start)?, date(next)?),
            };
            one(format!("\">=\"&{from}"));
            one(format!("\"<\"&{to}"));
        }
        Some(out)
    }

    /// Every combination of filter values that lets a row through. No row is in two of them.
    fn filters(&self) -> Option<Vec<Criteria>> {
        let mut out: Vec<Criteria> = vec![Vec::new()];
        for filter in &self.plan.filters {
            let column = self.column(filter.column);
            let ways = matches(filter)?;
            let longer = out.iter().flat_map(|so_far| {
                ways.iter().map(|way| {
                    let new = way.iter().map(|criterion| format!("{column},{criterion}"));
                    so_far.iter().cloned().chain(new).collect::<Criteria>()
                })
            });
            out = longer.collect();
            if out.len() > MOST_ALTERNATIVES {
                return None;
            }
        }
        Some(out)
    }

    fn measure(
        &self,
        measure: usize,
        alternatives: &[Criteria],
        filters: &[Criteria],
    ) -> Option<String> {
        let measure = &self.plan.values[measure];
        let column = measure.column.map(|at| self.column(at));
        let added = |all: &[Criteria], one: &dyn Fn(&Criteria) -> String| {
            all.iter().map(one).collect::<Vec<_>>().join("+")
        };
        let bracketed = |all: &[Criteria], text: String| match all.len() {
            1 => text,
            _ => format!("({text})"),
        };
        let rows = |criteria: &Criteria| match criteria.is_empty() {
            true => format!("ROWS({})", self.named(self.any)),
            false => format!("COUNTIFS({})", criteria.join(",")),
        };
        // `SUMIFS` and its kin, or the plain function when every row counts.
        let of = |name: &str, column: &str, criteria: &Criteria| match criteria.is_empty() {
            true => format!("{name}({column})"),
            false => format!("{name}IFS({column},{})", criteria.join(",")),
        };
        let sum = |column: &str, all: &[Criteria]| added(all, &|c| of("SUM", column, c));
        match (measure.how, column) {
            (Aggregate::Count, None) => Some(added(alternatives, &rows)),
            (Aggregate::Count, Some(column)) => Some(added(alternatives, &|criteria| {
                let empty = [criteria.as_slice(), &[format!("{column},\"\"")]].concat();
                format!("{}-{}", rows(criteria), rows(&empty))
            })),
            (Aggregate::Sum, Some(column)) => Some(sum(&column, alternatives)),
            (Aggregate::Share, Some(column)) => Some(format!(
                "{}/{}",
                bracketed(alternatives, sum(&column, alternatives)),
                bracketed(filters, sum(&column, filters))
            )),
            // Over several alternatives, one without rows would give an error or a 0 of its own.
            (Aggregate::Average, Some(column)) => match alternatives {
                [only] => Some(of("AVERAGE", &column, only)),
                _ => None,
            },
            (how @ (Aggregate::Min | Aggregate::Max), Some(column)) => match alternatives {
                [only] => {
                    Some(of(if how == Aggregate::Min { "MIN" } else { "MAX" }, &column, only))
                }
                _ => None,
            },
            _ => None,
        }
    }
}

/// The ways to pass a filter, each a list of criteria that all have to hold. None when criteria
/// cannot say it.
fn matches(filter: &Filter) -> Option<Vec<Criteria>> {
    let first = filter.values.first()?;
    let compared = |sign: &str, value: &CellValue, days: f64| match value {
        CellValue::Number(n) => number(sign, n + days),
        _ => None,
    };
    // Any time of a day is before the next one.
    let day = if filter.days { 1.0 } else { 0.0 };
    let (after, until) = if filter.days { (">=", "<") } else { (">", "<=") };
    let one = |criteria: Criteria| Some(vec![criteria]);
    match filter.op {
        Op::Equal => {
            // Excel takes `5` and `05` for one number, whose rows would count twice.
            let number = |value: &CellValue| match value {
                CellValue::Number(n) => Some(*n),
                CellValue::Text(text) => text.trim().parse::<f64>().ok(),
                _ => None,
            };
            let is_twice = |(i, value): (usize, &CellValue)| {
                let mut before = filter.values[..i].iter().filter(|other| *other != value);
                number(value).is_some_and(|n| before.any(|other| number(other) == Some(n)))
            };
            if filter.values.iter().enumerate().any(is_twice) {
                return None;
            }
            let mut ways: Vec<Criteria> = Vec::new();
            for value in &filter.values {
                let way = match filter.days {
                    true if *value != CellValue::Blank => {
                        vec![compared(">=", value, 0.0)?, compared("<", value, 1.0)?]
                    }
                    _ => vec![criterion("=", value)?],
                };
                let is_new = |other: &Criteria| other[0].to_lowercase() != way[0].to_lowercase();
                if ways.iter().all(is_new) {
                    ways.push(way);
                }
            }
            Some(ways)
        }
        Op::NotEqual if filter.days => None,
        Op::NotEqual => {
            let each = filter.values.iter().map(|value| criterion("<>", value));
            one(each.collect::<Option<_>>()?)
        }
        Op::Greater => one(vec![compared(after, first, day)?]),
        Op::GreaterOrEqual => one(vec![compared(">=", first, 0.0)?]),
        Op::Less => one(vec![compared("<", first, 0.0)?]),
        Op::LessOrEqual => one(vec![compared(until, first, day)?]),
        Op::Between => {
            one(vec![compared(">=", first, 0.0)?, compared(until, filter.to.as_ref()?, day)?])
        }
        Op::NotBetween => None,
    }
}

/// Whether a cell with this value, used as a criterion, matches that value alone.
fn reads_plainly(value: &CellValue) -> bool {
    match value {
        CellValue::Number(_) | CellValue::Bool(_) => true,
        CellValue::Text(text) => {
            let is_sign = |c| matches!(c, '=' | '<' | '>');
            !text.starts_with(is_sign)
                && !text.contains(['*', '?', '~'])
                && !is_ambiguous(text)
                && text.encode_utf16().count() <= LONGEST_CRITERION
        }
        CellValue::Blank | CellValue::Error { .. } => false,
    }
}

/// Whether a pivot takes a value for an empty cell.
fn is_blank(value: &CellValue) -> bool {
    match value {
        CellValue::Blank => true,
        CellValue::Text(text) => text.is_empty(),
        _ => false,
    }
}

/// Whether Excel would take some cell in a column of the pivot's source for another value than a pivot
/// does. `"<>"` keeps a cell with an empty text, such as `=""`, `"<>5"` leaves out the text `5` as well
/// as the number, and `"=0.05"` can find the text `5%`.
pub fn is_unclear(plan: &Plan, column: &str, cells: &[CellValue]) -> bool {
    let is_text = |value: &CellValue| matches!(value, CellValue::Text(_));
    let as_number = |value: &CellValue| match value {
        CellValue::Number(n) => Some(*n),
        CellValue::Text(text) => text.trim().parse::<f64>().ok(),
        _ => None,
    };
    let is_it = |at: usize| plan.reads[at].to_lowercase() == column.to_lowercase();
    let is_odd = |cell: &CellValue| matches!(cell, CellValue::Text(text) if is_ambiguous(text));

    let mut fields = plan.rows.iter().chain(&plan.columns);
    let is_grouped = fields.any(|field| field.by.is_none() && is_it(field.column));
    let filters = plan.filters.iter().filter(|f| is_it(f.column) && !f.days);
    let mut has_number = is_grouped && cells.iter().any(|cell| as_number(cell).is_some());
    for filter in filters.filter(|f| matches!(f.op, Op::Equal | Op::NotEqual)) {
        has_number |= filter.values.iter().any(|value| as_number(value).is_some());
        let is_other = |value: &CellValue, cell: &CellValue| {
            is_blank(value) && is_text(cell) && is_blank(cell)
                || (is_text(value) || is_text(cell))
                    && as_number(value).is_some_and(|n| as_number(cell) == Some(n))
                    && value != cell
        };
        if filter.op == Op::NotEqual
            && filter.values.iter().any(|value| cells.iter().any(|cell| is_other(value, cell)))
        {
            return true;
        }
    }
    has_number && cells.iter().any(is_odd)
}

/// The criterion that a value is this one, with `=` before it, or is not, with `<>`.
fn criterion(sign: &str, value: &CellValue) -> Option<String> {
    let text = match value {
        // Without a sign it matches an empty text as well as an empty cell.
        blank if is_blank(blank) => {
            return Some(if sign == "=" { "\"\"" } else { "\"<>\"" }.into());
        }
        CellValue::Number(n) => return number(sign, *n),
        // Inside the text, Excel would look for the word in the person's language.
        CellValue::Bool(b) => {
            return Some(format!("{}&{}", quoted(sign), if *b { "TRUE" } else { "FALSE" }));
        }
        CellValue::Text(text) if is_ambiguous(text) => return None,
        CellValue::Text(text) => text.replace('~', "~~").replace('*', "~*").replace('?', "~?"),
        CellValue::Blank | CellValue::Error { .. } => return None,
    };
    let text = format!("{sign}{text}");
    (text.encode_utf16().count() <= LONGEST_CRITERION).then(|| quoted(&text))
}

/// A criterion with a number. A fraction stands outside the text, which Excel would read with the
/// decimal mark of the person's region.
fn number(sign: &str, n: f64) -> Option<String> {
    let n = exact(n)?;
    Some(match n.contains('.') {
        true => format!("{}&{n}", quoted(sign)),
        false => quoted(&format!("{sign}{n}")),
    })
}

/// The names of months, and their short forms, in English, German, French, Spanish, Italian, Portuguese,
/// Dutch, Swedish, Danish and Norwegian. Excel reads a text by the region of the person who opens the
/// file.
const MONTHS: &str = "jan january januar januari janv janvier janeiro jänner jän feb february \
    februar februari febr févr février febrero febbraio fev fevereiro mar march marts märz mrz \
    maart mrt mars marzo março apr april avr avril abr abril aprile may mai mei maj mayo maggio \
    mag maio jun june juni juin junio giugno giu junho jul july juli juil juillet julio luglio \
    lug julho aug august augusti augustus août aoû agosto ago sep sept september septembre \
    septiembre setiembre settembre set setembro oct october oktober okt octobre octubre ottobre \
    ott outubro out nov november novembre noviembre novembro dec december des desember dezember \
    dez déc décembre diciembre dic dicembre dezembro ene enero gen gennaio";

/// How Excel writes TRUE and FALSE in those languages.
const YES_NO: &str = "true false wahr falsch vrai faux verdadero falso vero verdadeiro waar onwaar \
    sant falskt sand falsk sann usann";

/// Whether Excel would take this text for a value that other texts can have as well: a date such as
/// `1-2`, `3%`, `$5`, TRUE, or a number of which it loses digits. Plain numbers are fine, since the
/// calculation takes them as Excel does. In doubt it would.
fn is_ambiguous(text: &str) -> bool {
    let whole = text;
    let text = text.trim().to_lowercase();
    if text.parse::<f64>().is_ok() {
        // `1.2` is a day in February where dates have points.
        return text.len() < whole.len()
            || text.contains('.')
            || text.chars().filter(char::is_ascii_digit).count() > 15;
    }
    if !text.contains(|c: char| c.is_ascii_digit()) {
        return YES_NO.split_whitespace().any(|word| word == text);
    }
    let mut words = text.split(|c: char| !c.is_alphabetic()).filter(|word| !word.is_empty());
    match text.starts_with(char::is_alphabetic) {
        // A month comes first, as in `Jan 2027`, or a currency, as in `EUR 5`, `kr 5` or `R$ 5`.
        true => words.next().is_some_and(|word| {
            let after = &text[word.len()..];
            let is_code = word.chars().count() <= 3 && after.starts_with([' ', '\u{a0}', '$', '.']);
            is_code || MONTHS.split_whitespace().any(|month| month == word)
        }),
        // A number with a sign, a currency or a word, as in `10:30 PM`, or with a month among them.
        false => {
            let is_number = |c: char| c.is_ascii_digit() || c.is_whitespace();
            let start = text.trim_start_matches(|c: char| !is_number(c) && !c.is_alphabetic());
            let words: Vec<&str> = words.collect();
            // As in `5:30 p. m.`
            let is_short = |word: &&str| word.chars().count() <= 2;
            let is_month = |word: &&str| MONTHS.split_whitespace().any(|month| month == *word);
            !text.starts_with(['=', '<', '>'])
                && start.starts_with(is_number)
                && (words.len() <= 1 || words.iter().all(is_short) || words.iter().any(is_month))
        }
    }
}

/// A number as Excel reads it back. It keeps 15 digits.
fn exact(n: f64) -> Option<String> {
    let text = n.to_string();
    let digits = text.trim_start_matches(['-', '0', '.']).chars().filter(char::is_ascii_digit);
    (digits.count() <= 15).then_some(text)
}

fn date(serial: f64) -> Option<String> {
    let (year, month, day) = Date::from_serial(serial)?.ymd();
    Some(format!("DATE({year},{month},{day})"))
}

fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('"', "\"\""))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_that_excel_takes_for_other_values() {
        for text in [
            "1-2",
            "1/2",
            "3%",
            "$5",
            "5 Mar",
            "Jan 2027",
            "10:30 PM",
            "1,000",
            "true",
            "wahr",
            "Sand",
            "5 Mai",
            "12. März 2027",
            "Mai 5",
            "augusti 2027",
            "marts 2027",
            "EUR 5",
            "€5",
            "(5)",
            "2XL",
            "1.2",
            "R$ 5",
            "kr 5",
            "5:30 p. m.",
            " 5",
            "5 de mayo",
            "5 Mar 2027 10:30 PM",
        ] {
            assert!(is_ambiguous(text), "{text}");
        }
        assert!(is_ambiguous("4000123412341231"));
        for text in [
            "North",
            "Q1",
            "2027",
            "02110",
            "Area 5",
            "A-1b",
            "A1",
            "P-2",
            ">5",
            "Market 5",
            "5 to 9 riders",
            "12 Harbor Road",
            "May",
            "",
            "-",
        ] {
            assert!(!is_ambiguous(text), "{text}");
        }
    }
}
