//! Pivots: rows go in one at a time, and only the groups are kept, so a source of any size takes
//! the memory of its summary.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use sheet_model::files::{Aggregate, Op, Period};
use sheet_model::{CellValue, Date, ErrorCode};

use crate::Datum;
use crate::grid::{Grid, distinct};

/// The groups a pivot can have. Past this it is a list, not a summary.
pub const MOST_ROWS: usize = 10_000;
pub const MOST_COLUMNS: usize = 200;
/// The groups held while reading, before `top` puts the small ones together.
const MOST_GROUPS: usize = 1_000_000;
/// The different values held to count them, in all groups together.
const MOST_DISTINCT: usize = 2_000_000;

/// A pivot with its columns found and its filters read, ready to run. Its JSON says exactly what was
/// asked, so an answer can be told from an answer to something else.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    /// The columns to read, by name. Everything below counts from zero into this list.
    pub reads: Vec<String>,
    pub rows: Vec<Field>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub columns: Vec<Field>,
    pub values: Vec<Measure>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub filters: Vec<Filter>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub totals: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort: Option<Sort>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Field {
    pub column: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<Period>,
    pub label: String,
    /// The number format its labels are shown in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Measure {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<usize>,
    pub how: Aggregate,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Filter {
    pub column: usize,
    pub op: Op,
    /// Any of them for `equal`, none of them for `notEqual`, and one for the others.
    pub values: Vec<CellValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<CellValue>,
    /// Whether it compares whole days, whatever the time of day.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub days: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sort {
    /// The place of the value in the plan.
    pub value: usize,
    pub descending: bool,
}

/// What one group holds for one value.
#[derive(Clone, Debug, Default)]
struct Total {
    /// The rows of the group.
    rows: u64,
    /// Those with something in the column, or all of them when no column is counted.
    filled: u64,
    numbers: u64,
    sum: f64,
    /// What adding up has rounded away so far, so a million small amounts add up right.
    lost: f64,
    least: Option<f64>,
    most: Option<f64>,
    seen: Option<HashSet<Key>>,
    error: Option<ErrorCode>,
}

impl Total {
    fn add_number(&mut self, n: f64) {
        let sum = self.sum + n;
        self.lost +=
            if self.sum.abs() >= n.abs() { (self.sum - sum) + n } else { (n - sum) + self.sum };
        self.sum = sum;
    }

    /// Takes in a value. True when it is one more to hold.
    fn see(&mut self, value: Option<Datum>, how: Aggregate) -> bool {
        self.rows += 1;
        let Some(value) = value else {
            self.filled += 1;
            return false;
        };
        match value {
            Datum::Blank | Datum::Text("") => return false,
            Datum::Error(error) => {
                self.error.get_or_insert(error);
            }
            Datum::Number(n) => {
                self.numbers += 1;
                self.add_number(n);
                self.least = Some(self.least.map_or(n, |m| m.min(n)));
                self.most = Some(self.most.map_or(n, |m| m.max(n)));
            }
            Datum::Bool(_) | Datum::Text(_) => {}
        }
        self.filled += 1;
        how == Aggregate::Distinct && self.seen.get_or_insert_default().insert(Key::of(value))
    }

    fn join(&mut self, other: &Self) {
        self.rows += other.rows;
        self.filled += other.filled;
        self.numbers += other.numbers;
        self.add_number(other.sum);
        self.lost += other.lost;
        self.least = [self.least, other.least].into_iter().flatten().reduce(f64::min);
        self.most = [self.most, other.most].into_iter().flatten().reduce(f64::max);
        if let Some(seen) = &other.seen {
            self.seen.get_or_insert_default().extend(seen.iter().cloned());
        }
        self.error = self.error.or(other.error);
    }

    fn value(&self, how: Aggregate, whole: Option<&Total>) -> CellValue {
        let error = CellValue::error;
        match (how, self.error) {
            (Aggregate::Count, _) => return CellValue::Number(self.filled as f64),
            (_, Some(code)) => return error(code),
            _ => {}
        }
        let sum = self.sum + self.lost;
        match how {
            Aggregate::Count => unreachable!("it was answered above"),
            Aggregate::Sum => CellValue::number(sum),
            Aggregate::Distinct => {
                CellValue::Number(self.seen.as_ref().map_or(0, HashSet::len) as f64)
            }
            Aggregate::Average if self.rows == 0 => CellValue::Blank,
            Aggregate::Average if self.numbers == 0 => error(ErrorCode::Div0),
            Aggregate::Average => CellValue::number(sum / self.numbers as f64),
            Aggregate::Min => self.least.map_or(CellValue::Blank, CellValue::number),
            Aggregate::Max => self.most.map_or(CellValue::Blank, CellValue::number),
            Aggregate::Share => match whole {
                Some(Total { error: Some(code), .. }) => error(*code),
                Some(whole) if whole.sum + whole.lost != 0.0 => {
                    CellValue::number(sum / (whole.sum + whole.lost))
                }
                _ => error(ErrorCode::Div0),
            },
        }
    }
}

/// A value to tell groups apart by. Texts that differ only in case are one group, as in Excel.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Key {
    Blank,
    Number(u64),
    Bool(bool),
    Text(String),
    Error(ErrorCode),
}

impl Key {
    fn of(value: Datum) -> Self {
        match value {
            Datum::Blank | Datum::Text("") => Self::Blank,
            // Zero has two signs and is one number.
            Datum::Number(n) => Self::Number((n + 0.0).to_bits()),
            Datum::Bool(b) => Self::Bool(b),
            Datum::Text(text) => Self::Text(fold(text)),
            Datum::Error(error) => Self::Error(error),
        }
    }
}

fn fold(text: &str) -> String {
    match text.is_ascii() {
        true => text.to_ascii_lowercase(),
        false => text.to_uppercase().to_lowercase(),
    }
}

/// The groups of one field, numbered as they are first seen.
#[derive(Clone, Debug, Default)]
struct Names {
    /// Every spelling of a text, so most rows are found without making a new one.
    spellings: HashMap<String, u32>,
    others: HashMap<Key, u32>,
    shown: Vec<CellValue>,
}

impl Names {
    fn number(&mut self, value: Datum, by: Option<Period>) -> u32 {
        if let Datum::Text(text) = value
            && let Some(id) = self.spellings.get(text)
        {
            return *id;
        }
        let value = match (value, by) {
            (Datum::Number(n), Some(by)) => match period(n, by) {
                Some(start) => Datum::Number(start),
                None => Datum::Error(ErrorCode::Num),
            },
            // Only a date falls in a period.
            (Datum::Bool(_), Some(_)) => Datum::Error(ErrorCode::Value),
            (Datum::Text(text), Some(_)) if !text.is_empty() => Datum::Error(ErrorCode::Value),
            (value, _) => value,
        };
        let next = self.shown.len() as u32;
        let id = *self.others.entry(Key::of(value)).or_insert(next);
        if id == next {
            self.shown.push(match value {
                Datum::Blank | Datum::Text("") => CellValue::Blank,
                Datum::Number(n) => CellValue::Number(n + 0.0),
                Datum::Bool(b) => CellValue::Bool(b),
                Datum::Text(text) => CellValue::Text(text.to_string()),
                Datum::Error(error) => CellValue::error(error),
            });
        }
        if let Datum::Text(text) = value
            && self.spellings.len() < MOST_GROUPS
        {
            self.spellings.insert(text.to_string(), id);
        }
        id
    }
}

/// The first day of the period a date is in; for a year, its number.
pub fn period(serial: f64, by: Period) -> Option<f64> {
    let date = Date::from_serial(serial.floor())?;
    let (year, month, _) = date.ymd();
    let first = |month| Date::from_ymd(year, month, 1).map(Date::serial);
    match by {
        Period::Day => Some(date.serial()),
        // Day 2 was a Monday, and weeks start on one.
        Period::Week => Some(date.serial() - (date.serial() - 2.0).rem_euclid(7.0)),
        Period::Month => first(month),
        Period::Quarter => first((month - 1) / 3 * 3 + 1),
        Period::Year => Some(f64::from(year)),
    }
}

/// One row of the result: its groups by their column, and the totals of all of them.
struct Line<'a> {
    key: &'a [u32],
    cells: Vec<(usize, &'a Vec<Total>)>,
    whole: Vec<Total>,
}

/// The groups behind a pivot's rows and columns, before they were made into labels. A date in a period
/// is its first day; for a year, its number.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Keys {
    pub rows: Vec<Vec<CellValue>>,
    /// One without any fields when the values are not spread over columns.
    pub columns: Vec<Vec<CellValue>>,
    /// Whether a row for the groups that `top` left out comes after the others.
    pub rest: bool,
}

/// Why a pivot has no result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unsummed(pub String);

/// A pivot being worked out.
pub struct Tally {
    plan: Plan,
    rows: Vec<Names>,
    columns: Vec<Names>,
    groups: HashMap<Vec<u32>, Vec<Total>>,
    key: Vec<u32>,
    filters: Vec<Ready>,
    problem: Option<String>,
    /// The different values held.
    distinct: usize,
    /// The rows that came in, and those the filters let through.
    pub seen: u64,
    pub used: u64,
}

struct Ready {
    column: usize,
    op: Op,
    keys: HashSet<Key>,
    first: Option<CellValue>,
    to: Option<CellValue>,
    days: bool,
}

impl Tally {
    pub fn new(plan: Plan) -> Self {
        let datum = |value: &CellValue| Key::of(borrowed(value));
        let filters = plan.filters.iter().map(|filter| Ready {
            column: filter.column,
            op: filter.op,
            keys: filter.values.iter().map(datum).collect(),
            first: filter.values.first().cloned(),
            to: filter.to.clone(),
            days: filter.days,
        });
        Self {
            rows: vec![Names::default(); plan.rows.len()],
            columns: vec![Names::default(); plan.columns.len()],
            groups: HashMap::new(),
            key: Vec::new(),
            filters: filters.collect(),
            problem: None,
            distinct: 0,
            seen: 0,
            used: 0,
            plan,
        }
    }

    /// Takes in one row: the values of the plan's `reads`, in order. False when there is no use in
    /// going on.
    pub fn row(&mut self, row: &[Datum]) -> bool {
        self.seen += 1;
        for filter in &self.filters {
            match passes(filter, row[filter.column]) {
                Ok(true) => {}
                Ok(false) => return true,
                Err(error) => {
                    self.problem = Some(format!(
                        "row {} has {} in {}, so the filter on it cannot tell whether the row counts",
                        self.seen,
                        error.as_str(),
                        self.plan.reads[filter.column],
                    ));
                    return false;
                }
            }
        }
        self.used += 1;
        self.key.clear();
        for (field, names) in self.plan.rows.iter().zip(&mut self.rows) {
            self.key.push(names.number(row[field.column], field.by));
        }
        for (field, names) in self.plan.columns.iter().zip(&mut self.columns) {
            self.key.push(names.number(row[field.column], field.by));
        }
        let totals = match self.groups.get_mut(self.key.as_slice()) {
            Some(totals) => totals,
            None => {
                if self.groups.len() == MOST_GROUPS {
                    self.problem = Some(format!(
                        "it has more than {MOST_GROUPS} groups; group by something with fewer values"
                    ));
                    return false;
                }
                let new = vec![Total::default(); self.plan.values.len()];
                self.groups.entry(self.key.clone()).or_insert(new)
            }
        };
        for (value, total) in self.plan.values.iter().zip(totals) {
            let more = total.see(value.column.map(|column| row[column]), value.how);
            self.distinct += usize::from(more);
        }
        if self.distinct > MOST_DISTINCT {
            self.problem = Some(format!(
                "it has more than {MOST_DISTINCT} different values to count; count something with fewer, or \
                 filter the rows"
            ));
            return false;
        }
        true
    }

    /// Takes in so many rows at once, for a plan that reads no column.
    pub fn count(&mut self, rows: u64) {
        if !self.plan.reads.is_empty() || rows == 0 {
            return;
        }
        self.seen += rows;
        self.used += rows;
        let new = vec![Total::default(); self.plan.values.len()];
        for total in self.groups.entry(Vec::new()).or_insert(new) {
            total.rows += rows;
            total.filled += rows;
        }
    }

    pub fn finish(self) -> Result<Grid, Unsummed> {
        self.finish_with_keys().map(|(grid, _)| grid)
    }

    pub fn finish_with_keys(self) -> Result<(Grid, Keys), Unsummed> {
        if let Some(problem) = self.problem {
            return Err(Unsummed(problem));
        }
        let plan = &self.plan;
        let blank = || vec![Total::default(); plan.values.len()];
        let split = plan.rows.len();

        // The columns that the values are spread over, in order.
        let mut across: Vec<Vec<u32>> = match plan.columns.is_empty() {
            true => vec![Vec::new()],
            false => {
                let all = self.groups.keys().map(|key| key[split..].to_vec());
                all.collect::<HashSet<_>>().into_iter().collect()
            }
        };
        across.sort_by(|a, b| in_order(&self.columns, a, b));
        let wide = across.len() * plan.values.len();
        if wide > MOST_COLUMNS {
            return Err(Unsummed(format!(
                "it would have {wide} columns, and {MOST_COLUMNS} is the most; put the field in rows, or \
                 group it into fewer values"
            )));
        }
        let place: HashMap<&[u32], usize> =
            across.iter().enumerate().map(|(i, key)| (key.as_slice(), i)).collect();

        // Each row holds its groups and the totals of the whole row. Its cells are filled in only for the
        // rows that are shown, since most of them can be empty.
        let own_total = plan.totals && !plan.columns.is_empty();
        let whole_row = across.len();
        // One order, however the groups were held, so errors and rounding are the same each time.
        let mut groups: Vec<(&[u32], usize, &Vec<Total>)> = self
            .groups
            .iter()
            .map(|(key, totals)| (&key[..split], place[&key[split..]], totals))
            .collect();
        groups.sort_by(|a, b| in_order(&self.rows, a.0, b.0).then(a.1.cmp(&b.1)));
        let mut rows: Vec<Line> = Vec::new();
        let mut everything = vec![blank(); whole_row + 1];
        for (key, at, totals) in groups {
            if rows.last().is_none_or(|row| row.key != key) {
                rows.push(Line { key, cells: Vec::new(), whole: blank() });
            }
            let row = rows.last_mut().expect("one was just added");
            row.cells.push((at, totals));
            for sums in [&mut row.whole, &mut everything[at]] {
                sums.iter_mut().zip(totals).for_each(|(sum, part)| sum.join(part));
            }
        }
        for row in &rows {
            let sums = everything[whole_row].iter_mut();
            sums.zip(&row.whole).for_each(|(sum, part)| sum.join(part));
        }

        let grand = everything[whole_row].clone();
        let value =
            |at: usize, totals: &[Total]| totals[at].value(plan.values[at].how, Some(&grand[at]));
        if let Some(sort) = &plan.sort {
            // Rows without a number go last, either way.
            let number = |row: &Line| match value(sort.value, &row.whole) {
                CellValue::Number(n) => Some(n),
                _ => None,
            };
            rows.sort_by(|a, b| match (number(a), number(b)) {
                (Some(a), Some(b)) if sort.descending => b.total_cmp(&a),
                (Some(a), Some(b)) => a.total_cmp(&b),
                (a, b) => b.is_some().cmp(&a.is_some()),
            });
        }
        let mut other = None;
        if let Some(top) = plan.top.map(|top| top as usize).filter(|top| rows.len() > *top) {
            let mut sums = vec![blank(); whole_row + 1];
            for row in rows.drain(top..) {
                for (at, totals) in row.cells {
                    sums[at].iter_mut().zip(totals).for_each(|(sum, part)| sum.join(part));
                }
                sums[whole_row].iter_mut().zip(&row.whole).for_each(|(sum, part)| sum.join(part));
            }
            other = Some(sums);
        }
        if rows.len() > MOST_ROWS {
            return Err(Unsummed(format!(
                "it would have {} rows, and {MOST_ROWS} is the most; group by something with fewer \
                 values, or set `top`",
                rows.len()
            )));
        }

        let cells = |cells: &[Vec<Total>]| -> Vec<CellValue> {
            let shown = &cells[..whole_row + usize::from(own_total)];
            let each = |totals: &Vec<Total>| {
                (0..plan.values.len()).map(|at| value(at, totals)).collect::<Vec<_>>()
            };
            shown.iter().flat_map(each).collect()
        };
        let label = |text: &str| {
            let first = CellValue::Text(text.to_string());
            (0..split).map(move |i| if i == 0 { first.clone() } else { CellValue::Blank })
        };
        let mut out: Vec<Vec<CellValue>> = rows
            .iter()
            .map(|row| {
                let labels = row.key.iter().zip(&self.rows).zip(&plan.rows);
                let labels = labels
                    .map(|((id, names), field)| row_label(&names.shown[*id as usize], field.by));
                let mut full = vec![blank(); whole_row + 1];
                for (at, totals) in &row.cells {
                    full[*at].clone_from(totals);
                }
                full[whole_row].clone_from(&row.whole);
                labels.chain(cells(&full)).collect()
            })
            .collect();
        if let Some(other) = &other {
            out.push(label("Other").chain(cells(other)).collect());
        }
        // Without row fields the one row is for everything already.
        let totals = plan.totals && split > 0;
        if totals || split == 0 {
            if split == 0 {
                out.clear();
            }
            out.push(label("Total").chain(cells(&everything)).collect());
        }

        let mut columns: Vec<String> = plan.rows.iter().map(|field| field.label.clone()).collect();
        let mut formats: Vec<Option<String>> = plan
            .rows
            .iter()
            .map(|field| match field.by {
                Some(Period::Day | Period::Week) => Some("date".to_string()),
                Some(Period::Month) => Some("month".to_string()),
                Some(Period::Year) => Some("year".to_string()),
                Some(Period::Quarter) => None,
                None => field.format.clone(),
            })
            .collect();
        for key in across.iter().map(Some).chain(own_total.then_some(None)) {
            let over = key.map(|key| {
                let parts = key.iter().zip(&self.columns).zip(&plan.columns);
                let parts = parts
                    .map(|((id, names), field)| column_label(&names.shown[*id as usize], field));
                parts.collect::<Vec<_>>().join(", ")
            });
            for measure in &plan.values {
                columns.push(match &over {
                    _ if plan.columns.is_empty() => measure.label.clone(),
                    Some(over) if plan.values.len() == 1 => over.clone(),
                    Some(over) => format!("{over}: {}", measure.label),
                    None if plan.values.len() == 1 => "Total".to_string(),
                    None => format!("Total: {}", measure.label),
                });
                formats.push(measure.format.clone());
            }
        }
        let shown = |names: &[Names], key: &[u32]| -> Vec<CellValue> {
            names.iter().zip(key).map(|(names, id)| names.shown[*id as usize].clone()).collect()
        };
        let keys = Keys {
            // Without row fields the one row is for everything, not for a group.
            rows: match split {
                0 => Vec::new(),
                _ => rows.iter().map(|row| shown(&self.rows, row.key)).collect(),
            },
            columns: across.iter().map(|key| shown(&self.columns, key)).collect(),
            rest: other.is_some(),
        };
        let grid = Grid {
            columns: distinct(columns),
            formats,
            labels: split,
            rows: out,
            totals,
            cut_from: None,
        };
        Ok((grid, keys))
    }
}

fn borrowed(value: &CellValue) -> Datum<'_> {
    match value {
        CellValue::Blank => Datum::Blank,
        CellValue::Number(n) => Datum::Number(*n),
        CellValue::Bool(b) => Datum::Bool(*b),
        CellValue::Text(text) => Datum::Text(text),
        CellValue::Error { error } => Datum::Error(*error),
    }
}

impl<'a> From<&'a CellValue> for Datum<'a> {
    fn from(value: &'a CellValue) -> Self {
        borrowed(value)
    }
}

/// Whether a filter lets a value through. An error in the value has no answer.
fn passes(filter: &Ready, value: Datum) -> Result<bool, ErrorCode> {
    use std::cmp::Ordering::{Equal, Greater, Less};
    if let Datum::Error(error) = value {
        return Err(error);
    }
    let value = match value {
        Datum::Number(n) if filter.days => Datum::Number(n.floor()),
        value => value,
    };
    if matches!(filter.op, Op::Equal | Op::NotEqual) {
        return Ok(filter.keys.contains(&Key::of(value)) == (filter.op == Op::Equal));
    }
    // A number and a text have no order between them, so such a row does not count.
    let compared = |with: &Option<CellValue>| {
        let with = with.as_ref()?;
        match (value, borrowed(with)) {
            (Datum::Number(a), Datum::Number(b)) => a.partial_cmp(&b),
            (Datum::Text(a), Datum::Text(b)) => Some(fold(a).cmp(&fold(b))),
            _ => None,
        }
    };
    let Some(first) = compared(&filter.first) else { return Ok(false) };
    Ok(match filter.op {
        Op::Greater => first == Greater,
        Op::Less => first == Less,
        Op::GreaterOrEqual => first != Less,
        Op::LessOrEqual => first != Greater,
        Op::Between | Op::NotBetween => {
            let Some(last) = compared(&filter.to) else { return Ok(false) };
            (first != Less && matches!(last, Less | Equal)) == (filter.op == Op::Between)
        }
        Op::Equal | Op::NotEqual => unreachable!("answered above"),
    })
}

/// The order of two groups, field by field: numbers, texts, booleans, errors, and blanks last.
fn in_order(fields: &[Names], a: &[u32], b: &[u32]) -> std::cmp::Ordering {
    let rank = |value: &CellValue| match value {
        CellValue::Number(_) => 0,
        CellValue::Text(_) => 1,
        CellValue::Bool(_) => 2,
        CellValue::Error { .. } => 3,
        CellValue::Blank => 4,
    };
    let compare = |a: &CellValue, b: &CellValue| match (a, b) {
        (CellValue::Number(a), CellValue::Number(b)) => a.total_cmp(b),
        (CellValue::Text(a), CellValue::Text(b)) => fold(a).cmp(&fold(b)),
        (CellValue::Bool(a), CellValue::Bool(b)) => a.cmp(b),
        (CellValue::Error { error: a }, CellValue::Error { error: b }) => {
            a.as_str().cmp(b.as_str())
        }
        _ => rank(a).cmp(&rank(b)),
    };
    let fields = fields.iter().zip(a.iter().zip(b));
    let mut each =
        fields.map(|(names, (a, b))| compare(&names.shown[*a as usize], &names.shown[*b as usize]));
    each.find(|order| order.is_ne()).unwrap_or(std::cmp::Ordering::Equal)
}

/// How a group shows at the start of its row. A date stays one, in the column's format.
fn row_label(value: &CellValue, by: Option<Period>) -> CellValue {
    match (value, by) {
        (CellValue::Blank, _) => CellValue::Text("(blank)".into()),
        (CellValue::Number(n), Some(Period::Quarter)) => {
            quarter(*n).map_or(CellValue::error(ErrorCode::Num), CellValue::Text)
        }
        _ => value.clone(),
    }
}

fn quarter(serial: f64) -> Option<String> {
    let (year, month, _) = Date::from_serial(serial)?.ymd();
    Some(format!("{year} Q{}", (month - 1) / 3 + 1))
}

/// How a group reads in a header, which is always text.
fn column_label(value: &CellValue, field: &Field) -> String {
    let is_date = matches!(field.format.as_deref(), Some("date" | "datetime"));
    match (value, field.by) {
        (CellValue::Blank, _) => "(blank)".into(),
        (CellValue::Text(text), _) => text.clone(),
        (CellValue::Bool(b), _) => if *b { "TRUE" } else { "FALSE" }.into(),
        (CellValue::Error { error }, _) => error.as_str().into(),
        (CellValue::Number(n), Some(Period::Year)) => n.to_string(),
        (CellValue::Number(n), Some(Period::Quarter)) => quarter(*n).unwrap_or_default(),
        (CellValue::Number(n), by) => match Date::from_serial(*n) {
            Some(date) if by == Some(Period::Month) => date.to_string()[..7].to_string(),
            Some(date) if by.is_some() || is_date => date.to_string(),
            _ => n.to_string(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(column: usize, by: Option<Period>, label: &str) -> Field {
        Field { column, by, label: label.into(), format: None }
    }

    fn measure(column: Option<usize>, how: Aggregate, label: &str) -> Measure {
        Measure { column, how, label: label.into(), format: None }
    }

    fn plan(rows: Vec<Field>, columns: Vec<Field>, values: Vec<Measure>) -> Plan {
        let reads = ["Region", "Day", "Rides"].map(String::from).to_vec();
        Plan { reads, rows, columns, values, filters: vec![], totals: true, sort: None, top: None }
    }

    fn rides() -> Vec<[Datum<'static>; 3]> {
        let day = |text: &str| Datum::Number(text.parse::<Date>().unwrap().serial());
        vec![
            [Datum::Text("North"), day("2027-01-05"), Datum::Number(10.0)],
            [Datum::Text("south"), day("2027-01-20"), Datum::Number(5.0)],
            [Datum::Text("NORTH"), day("2027-02-28"), Datum::Number(7.0)],
            [Datum::Text("South"), day("2027-05-01"), Datum::Blank],
            [Datum::Blank, day("2027-05-02"), Datum::Number(1.0)],
        ]
    }

    fn run(plan: Plan) -> Result<Grid, Unsummed> {
        let mut tally = Tally::new(plan);
        for row in rides() {
            if !tally.row(&row) {
                break;
            }
        }
        tally.finish()
    }

    /// The rows as text, to compare at a glance.
    fn shown(grid: &Grid) -> Vec<String> {
        let text = |value: &CellValue| match value {
            CellValue::Blank => "-".to_string(),
            CellValue::Number(n) => n.to_string(),
            CellValue::Text(text) => text.clone(),
            CellValue::Bool(b) => b.to_string(),
            CellValue::Error { error } => error.as_str().to_string(),
        };
        grid.rows.iter().map(|r| r.iter().map(text).collect::<Vec<_>>().join(" ")).collect()
    }

    #[test]
    fn every_way_of_summing_up() {
        use Aggregate::*;
        let values = [Sum, Count, Distinct, Average, Min, Max, Share]
            .map(|how| measure(Some(2), how, &format!("{how:?}")));
        let grid = run(plan(vec![field(0, None, "Region")], vec![], values.to_vec())).unwrap();
        assert_eq!(grid.columns[..3], ["Region", "Sum", "Count"]);
        assert_eq!(
            shown(&grid),
            [
                format!("North 17 2 2 8.5 7 10 {}", 17.0 / 23.0),
                format!("south 5 1 1 5 5 5 {}", 5.0 / 23.0),
                format!("(blank) 1 1 1 1 1 1 {}", 1.0 / 23.0),
                "Total 23 4 4 5.75 1 10 1".to_string(),
            ]
        );
        assert!(grid.totals);
        // Rows are counted when there is no column to count.
        let rows = run(plan(vec![], vec![], vec![measure(None, Count, "Rows")])).unwrap();
        assert_eq!(rows.rows.len(), 1);
    }

    #[test]
    fn counting_rows_counts_all_of_them() {
        let grid =
            run(plan(vec![], vec![], vec![measure(None, Aggregate::Count, "Rows")])).unwrap();
        assert_eq!(shown(&grid), ["5"]);
        assert!(!grid.totals);
    }

    #[test]
    fn dates_go_into_periods_and_fields_into_columns() {
        let sum = || vec![measure(Some(2), Aggregate::Sum, "Rides")];
        let grid = run(plan(
            vec![field(1, Some(Period::Quarter), "Quarter")],
            vec![field(0, None, "Region")],
            sum(),
        ))
        .unwrap();
        assert_eq!(grid.columns, ["Quarter", "North", "south", "(blank)", "Total"]);
        assert_eq!(shown(&grid), ["2027 Q1 17 5 0 22", "2027 Q2 0 0 1 1", "Total 17 5 1 23"]);
        let grid = run(plan(vec![field(1, Some(Period::Month), "Month")], vec![], sum())).unwrap();
        assert_eq!(grid.formats[0].as_deref(), Some("month"));
        assert_eq!(
            grid.rows[1][0],
            CellValue::Number("2027-02-01".parse::<Date>().unwrap().serial())
        );
        let months = plan(vec![], vec![field(1, Some(Period::Month), "Month")], sum());
        assert_eq!(run(months).unwrap().columns, ["2027-01", "2027-02", "2027-05", "Total"]);
        let monday = "2027-01-04".parse::<Date>().unwrap().serial();
        assert_eq!(period(monday + 6.9, Period::Week), Some(monday));
        assert_eq!(period(monday - 1.0, Period::Week), Some(monday - 7.0));
        assert_eq!(period(5.0, Period::Week), None);
    }

    #[test]
    fn the_largest_rows_are_kept_and_the_rest_put_together() {
        let mut plan = plan(
            vec![field(0, None, "Region")],
            vec![],
            vec![measure(Some(2), Aggregate::Sum, "Rides")],
        );
        plan.sort = Some(Sort { value: 0, descending: true });
        plan.top = Some(1);
        assert_eq!(shown(&run(plan).unwrap()), ["North 17", "Other 6", "Total 23"]);
    }

    #[test]
    fn filters_choose_rows_whatever_the_case() {
        let filtered = |column, op, values: Vec<CellValue>, to| {
            let mut plan = plan(vec![], vec![], vec![measure(None, Aggregate::Count, "Rows")]);
            plan.filters = vec![Filter { column, op, values, to, days: false }];
            shown(&run(plan).unwrap()).remove(0)
        };
        let text = |t: &str| CellValue::Text(t.into());
        let n = CellValue::Number;
        assert_eq!(filtered(0, Op::Equal, vec![text("SOUTH")], None), "2");
        assert_eq!(filtered(0, Op::Equal, vec![text("south"), text("north")], None), "4");
        assert_eq!(filtered(0, Op::NotEqual, vec![text("south")], None), "3");
        assert_eq!(filtered(2, Op::GreaterOrEqual, vec![n(7.0)], None), "2");
        assert_eq!(filtered(2, Op::Between, vec![n(1.0)], Some(n(5.0))), "2");
        assert_eq!(filtered(2, Op::NotBetween, vec![n(1.0)], Some(n(5.0))), "2");
        assert_eq!(filtered(2, Op::Less, vec![text("x")], None), "0");
    }

    #[test]
    fn a_bad_value_marks_what_it_reaches() {
        let bad = [Datum::Text("North"), Datum::Number(46_000.0), Datum::Error(ErrorCode::Value)];
        let sum = vec![measure(Some(2), Aggregate::Sum, "Rides")];
        let mut tally = Tally::new(plan(vec![field(0, None, "Region")], vec![], sum.clone()));
        for row in rides().iter().chain([&bad]) {
            tally.row(row);
        }
        let grid = tally.finish().unwrap();
        assert_eq!(shown(&grid), ["North #VALUE!", "south 5", "(blank) 1", "Total #VALUE!"]);

        let mut filtered = plan(vec![], vec![], sum);
        filtered.filters = vec![Filter {
            days: false,
            column: 2,
            op: Op::Greater,
            values: vec![CellValue::Number(0.0)],
            to: None,
        }];
        let mut tally = Tally::new(filtered);
        assert!(!tally.row(&bad));
        assert!(tally.finish().unwrap_err().0.contains("row 1 has #VALUE! in Rides"));
    }

    #[test]
    fn a_million_small_amounts_add_up_right() {
        let sum = vec![measure(Some(2), Aggregate::Sum, "Rides")];
        let mut tally = Tally::new(plan(vec![], vec![], sum));
        for _ in 0..1_000_000 {
            tally.row(&[Datum::Blank, Datum::Blank, Datum::Number(0.1)]);
        }
        assert_eq!(tally.finish().unwrap().rows[0][0], CellValue::Number(100_000.0));
    }

    #[test]
    fn a_filter_by_day_takes_in_the_whole_day() {
        let at = |text: &str| text.parse::<Date>().unwrap().serial();
        let mut plan = plan(vec![], vec![], vec![measure(None, Aggregate::Count, "Rows")]);
        plan.filters = vec![Filter {
            column: 1,
            op: Op::Between,
            values: vec![CellValue::Number(at("2027-01-01"))],
            to: Some(CellValue::Number(at("2027-01-31"))),
            days: true,
        }];
        let mut tally = Tally::new(plan);
        for time in ["2027-01-31T09:30:00", "2027-02-01", "2027-01-01"] {
            tally.row(&[Datum::Blank, Datum::Number(at(time)), Datum::Blank]);
        }
        assert_eq!(tally.finish().unwrap().rows, [[CellValue::Number(2.0)]]);
    }

    #[test]
    fn a_result_too_large_is_refused_before_it_is_laid_out() {
        let fields = || (vec![field(0, None, "Customer")], vec![field(1, None, "Product")]);
        let tally = |top| {
            let (rows, columns) = fields();
            let mut plan = plan(rows, columns, vec![measure(Some(2), Aggregate::Sum, "Rides")]);
            plan.top = top;
            let mut tally = Tally::new(plan);
            for i in 0..20_000 {
                let (customer, product) = (f64::from(i), f64::from(i % 150));
                tally.row(&[Datum::Number(customer), Datum::Number(product), Datum::Number(1.0)]);
            }
            tally.finish()
        };
        assert!(tally(None).unwrap_err().0.contains("20000 rows"));
        let grid = tally(Some(2)).unwrap();
        assert_eq!(grid.rows.len(), 4);
        assert_eq!(grid.rows[2][151], CellValue::Number(19_998.0));
        assert_eq!(grid.rows[3][151], CellValue::Number(20_000.0));
    }

    #[test]
    fn two_errors_in_a_row_show_the_same_one_every_time() {
        let shown = || {
            let (rows, columns) = (vec![field(0, None, "Region")], vec![field(1, None, "Rider")]);
            let plan = plan(rows, columns, vec![measure(Some(2), Aggregate::Sum, "Rides")]);
            let mut tally = Tally::new(plan);
            for (rider, error) in
                [("Member", ErrorCode::NotAvailable), ("Casual", ErrorCode::Value)]
            {
                tally.row(&[Datum::Text("North"), Datum::Text(rider), Datum::Error(error)]);
            }
            tally.finish().unwrap().rows[0][3].clone()
        };
        assert!((0..20).all(|_| shown() == CellValue::error(ErrorCode::Value)));
    }

    #[test]
    fn too_many_different_values_to_count_stop_it() {
        let mut tally =
            Tally::new(plan(vec![], vec![], vec![measure(Some(2), Aggregate::Distinct, "Ids")]));
        tally.distinct = MOST_DISTINCT - 1;
        let mut row = |id| tally.row(&[Datum::Blank, Datum::Blank, Datum::Number(id)]);
        assert!(row(1.0) && row(1.0) && !row(2.0));
        assert!(tally.finish().unwrap_err().0.contains("different values to count"));
    }
}
