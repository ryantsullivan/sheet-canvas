//! Waterfall charts as stacked columns. Excel's own kind is one that older versions and most other
//! programs leave blank, and columns need cells that say where each bar begins and ends. Those are formulas
//! on a hidden sheet, so the chart follows the numbers in Excel too.
//!
//! `sheet-import` reads the first cell of that sheet and the columns below to make a waterfall of it again,
//! so change both together.

use sheet_chart::Look;
use sheet_chart::waterfall::{self, Step};
use sheet_model::files;
use sheet_model::reference::quoted;
use sheet_model::style::Rgb;
use sheet_model::{CellPos, CellRange, CellValue, ErrorCode};

use crate::book::{Cell, ChartRange, Series, SeriesName, Sheet, Style};

/// What the sheet is called, unless the workbook has one of that name.
pub const SHEET: &str = "Chart steps";
/// What its first cell says.
pub const ABOUT: &str = "The waterfall charts of this workbook draw these cells.";

/// The columns of a chart's block, whose first row has their names. The first one has the name of the
/// series, and below it the values as they are written over the bars.
const VALUE: u32 = 1;
const START: u32 = 2;
const END: u32 = 3;
const BASE: u32 = 4;
/// For each kind of bar, in the order of `Step::ALL`, its part above zero and its part below.
const PARTS: u32 = 5;
const LABEL: u32 = 11;
/// The names of the bars, for a chart that leaves some out.
const CATEGORY: u32 = 12;
const HEADS: [&str; 10] = [
    "Start",
    "End",
    "Base",
    "Total",
    "Total below zero",
    "Increase",
    "Increase below zero",
    "Decrease",
    "Decrease below zero",
    "Label",
];

pub struct Waterfall<'a> {
    pub spec: &'a files::Chart,
    pub look: &'a Look,
    /// What the chart draws, and the name in the file of the sheet that it is on.
    pub values: ChartRange,
    pub held: Vec<CellValue>,
    /// The values that a table's filter hides, by their place from 0. They are no steps, and their cells
    /// come after the block, where `sheet-import` finds them.
    pub filtered: Vec<usize>,
    /// By their place from 0.
    pub totals: Vec<usize>,
    pub categories: Option<ChartRange>,
    /// What the cells with the names of the bars hold, and their number format.
    pub named: Vec<CellValue>,
    pub named_format: Option<String>,
    /// The cell with the name of the series, if it is in one, and what it says.
    pub name: (Option<ChartRange>, CellValue),
    /// The number format of the values.
    pub format: Option<String>,
}

/// The number that a formula of ours comes to.
type Found = Result<f64, ErrorCode>;

impl Waterfall<'_> {
    /// Writes the chart's cells below the others on `sheet`, and gives the series that read them: the
    /// columns, and the line without a look of its own that carries the labels.
    pub fn write(&self, sheet: &mut Sheet) -> (Vec<Series>, Option<Vec<Series>>) {
        if sheet.cells.is_empty() {
            put(sheet, (1, 1), None, CellValue::Text(ABOUT.into()), None);
        }
        let head = sheet.cells.keys().next_back().map_or(0, |at| at.row) + 2;
        let (name, says) = &self.name;
        put(
            sheet,
            (head, VALUE),
            name.as_ref().map(|at| format!("={}", address(at))),
            says.clone(),
            None,
        );
        for (col, name) in (START..).zip(HEADS) {
            put(sheet, (head, col), None, CellValue::Text(name.into()), None);
        }
        let first = head + 1;
        let mut level: Found = Ok(0.0);
        let cell_of = |of: &ChartRange, n: usize| {
            let range = CellRange::cell(of.range.cells().nth(n)?);
            Some(address(&ChartRange { sheet: of.sheet.clone(), range }))
        };
        let is_out = |n: &usize| self.filtered.contains(n);
        let (out, steps): (Vec<usize>, Vec<usize>) = (0..self.held.len()).partition(is_out);
        let count = steps.len() as u32;
        for (row, n) in (first..).zip(steps.into_iter().chain(out)) {
            let Some(from) = cell_of(&self.values, n) else { continue };
            let value = &self.held[n];
            let is_total = self.totals.contains(&n);
            let is_blank = *value == CellValue::Blank;
            // The names of the bars are no longer beside each other in the workbook.
            if !self.filtered.is_empty()
                && let Some(at) = self.categories.as_ref().and_then(|all| cell_of(all, n))
            {
                let shown = self.named.get(n).cloned().unwrap_or_default();
                let format = self.named_format.clone();
                put(
                    sheet,
                    (row, CATEGORY),
                    Some(format!("=IF(ISBLANK({at}),\"\",{at})")),
                    shown,
                    format,
                );
            }
            let label = Some(format!("=IF(ISBLANK({from}),\"\",{from})"));
            if row >= first + count {
                let shown = if is_blank { CellValue::Text(String::new()) } else { value.clone() };
                put(sheet, (row, VALUE), label, shown, self.format.clone());
                if is_total {
                    put(sheet, (row, PARTS), None, CellValue::Number(0.0), None);
                }
                continue;
            }
            let own: Found = match value {
                CellValue::Blank => Ok(0.0),
                CellValue::Number(n) => Ok(*n),
                CellValue::Bool(is_true) => Ok(f64::from(u8::from(*is_true))),
                CellValue::Text(_) => Err(ErrorCode::Value),
                CellValue::Error { error } => Err(*error),
            };
            // An empty cell is no step, and leaves the level where it is.
            let above = if row == first { "0".to_string() } else { format!("C{}", row - 1) };
            let (start, start_formula) = match is_total {
                true => (
                    if is_blank { level } else { Ok(0.0) },
                    format!("=IF(ISBLANK({from}),{above},0)"),
                ),
                false => (level, format!("={above}")),
            };
            let end = match is_blank {
                true => start,
                false => start.and_then(|start| own.map(|own| start + own)),
            };
            level = end;
            let shown = if is_blank { CellValue::Text(String::new()) } else { value.clone() };
            let format = match is_total {
                true => self.format.clone(),
                false => Some(signed(self.format.as_deref())),
            };
            put(sheet, (row, VALUE), label, shown, format);
            let mut number = |col: u32, formula: String, found: Found| {
                put(sheet, (row, col), Some(formula), value_of(found), self.format.clone());
            };
            number(START, start_formula, start);
            number(END, format!("=IF(ISBLANK({from}),B{row},B{row}+{from})"), end);
            let ends = start.and_then(|start| end.map(|end| (start.min(end), start.max(end))));
            let of = |part: fn((f64, f64)) -> f64| ends.map(part);
            let (low, high) = (format!("MIN(B{row},C{row})"), format!("MAX(B{row},C{row})"));
            number(
                BASE,
                format!("=MAX(0,{low})+MIN(0,{high})"),
                of(|(low, high)| low.max(0.0) + high.min(0.0)),
            );
            let over = of(|(low, high)| high.max(0.0) - low.max(0.0));
            let under = of(|(low, high)| low.min(0.0) - high.min(0.0));
            let is_up = start.and_then(|start| end.map(|end| end >= start));
            for (kind, col) in Step::ALL.into_iter().zip((PARTS..).step_by(2)) {
                if (kind == Step::Total) != is_total {
                    continue;
                }
                let parts = [
                    (format!("MAX(0,{high})-MAX(0,{low})"), over),
                    (format!("MIN(0,{low})-MIN(0,{high})"), under),
                ];
                for (col, (formula, found)) in (col..).zip(parts) {
                    let (sign, is_it) = match kind {
                        Step::Total => {
                            number(col, format!("={formula}"), found);
                            continue;
                        }
                        Step::Up => (">=", is_up),
                        Step::Down => ("<", is_up.map(|is_up| !is_up)),
                    };
                    let found = is_it.and_then(|is_it| if is_it { found } else { Ok(0.0) });
                    number(col, format!("=IF(C{row}{sign}B{row},{formula},0)"), found);
                }
            }
            number(LABEL, format!("={high}"), of(|(_, high)| high));
        }
        // With all of them left out there is still a chart, of one blank row.
        self.series(&sheet.name, (first, first + count.max(1) - 1))
    }

    fn series(&self, sheet: &str, rows: (u32, u32)) -> (Vec<Series>, Option<Vec<Series>>) {
        let range = |col: u32| ChartRange {
            sheet: sheet.to_string(),
            range: CellRange::new(CellPos::new(rows.0, col), CellPos::new(rows.1, col)),
        };
        let one = |name: &str, col: u32| Series {
            name: SeriesName::Text(name.into()),
            categories: match self.filtered.is_empty() {
                true => self.categories.clone(),
                false => self.categories.as_ref().map(|_| range(CATEGORY)),
            },
            values: range(col),
            color: None,
            below: None,
            points: Vec::new(),
            labels: false,
            label_format: None,
            texts: None,
            is_listed: false,
            second_axis: false,
        };
        let own = &self.spec.series[0];
        let mut columns = vec![one(HEADS[(BASE - START) as usize], BASE)];
        for (kind, col) in Step::ALL.into_iter().zip((PARTS..).step_by(2)) {
            let color = |at| hex(waterfall::color(self.spec, self.look, kind, at));
            let points: Vec<Option<u32>> = match own.highlight.is_empty() {
                true => Vec::new(),
                false => (0..=(rows.1 - rows.0) as usize).map(|at| Some(color(at))).collect(),
            };
            for (col, is_listed) in [(col, true), (col + 1, false)] {
                columns.push(Series {
                    color: Some(hex(waterfall::step_color(self.spec, self.look, kind))),
                    points: points.clone(),
                    is_listed,
                    ..one(HEADS[(col - START) as usize], col)
                });
            }
        }
        let labels = Series {
            labels: true,
            texts: Some(range(VALUE)),
            ..one(HEADS[(LABEL - START) as usize], LABEL)
        };
        (columns, own.labels.then(|| vec![labels]))
    }

    /// The lowest and the highest point of the bars.
    pub fn ends(held: &[CellValue], totals: &[usize]) -> Vec<f64> {
        let read = |value: &CellValue| match value {
            CellValue::Blank => waterfall::Value::Blank,
            CellValue::Number(n) => waterfall::Value::Known(*n),
            _ => waterfall::Value::Unknown,
        };
        let found = waterfall::levels(&held.iter().map(read).collect::<Vec<_>>(), totals);
        found.levels.into_iter().flatten().flat_map(|(from, to)| [from, to]).collect()
    }
}

fn put(
    sheet: &mut Sheet,
    (row, col): (u32, u32),
    formula: Option<String>,
    value: CellValue,
    number_format: Option<String>,
) {
    let style = Style { number_format, ..Style::default() };
    let cell = Cell { value, formula, style, ..Cell::default() };
    sheet.cells.insert(CellPos::new(row, col), cell);
}

fn address(at: &ChartRange) -> String {
    format!("{}!{}", quoted(&at.sheet), at.range.start)
}

fn value_of(found: Found) -> CellValue {
    found.map_or_else(CellValue::error, CellValue::number)
}

fn hex(Rgb(r, g, b): Rgb) -> u32 {
    u32::from_be_bytes([0, r, g, b])
}

/// A number format that shows a number above zero with its sign, as the page does for a step.
pub fn signed(code: Option<&str>) -> String {
    let code = code.unwrap_or("General");
    let mut parts = vec![String::new()];
    let (mut in_quotes, mut is_escaped) = (false, false);
    for c in code.chars() {
        if c == ';' && !in_quotes && !is_escaped {
            parts.push(String::new());
            continue;
        }
        in_quotes ^= c == '"' && !is_escaped;
        is_escaped = c == '\\' && !is_escaped && !in_quotes;
        parts.last_mut().expect("it starts with one").push(c);
    }
    // One with conditions says itself which numbers a part is for.
    if ["[<", "[>", "[="].iter().any(|sign| code.contains(sign)) {
        return code.to_string();
    }
    let first = parts[0].clone();
    // A colour comes before anything else. `[$` begins a currency.
    let at = if first.starts_with('[') && !first.starts_with("[$") {
        first.find(']').map_or(0, |at| at + 1)
    } else {
        0
    };
    let (color, rest) = first.split_at(at);
    // One that shows the sign by itself is left alone.
    if rest.starts_with(['+']) || rest.starts_with("\"+") || rest.starts_with("\\+") {
        return code.to_string();
    }
    let below = parts.get(1).cloned().unwrap_or_else(|| format!("{color}-{rest}"));
    let zero = parts.get(2).cloned().unwrap_or_else(|| first.clone());
    let text = parts.get(3).map(|text| format!(";{text}")).unwrap_or_default();
    format!("{color}+{rest};{below};{zero}{text}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_shows_its_sign() {
        assert_eq!(signed(None), "+General;-General;General");
        assert_eq!(signed(Some("$#,##0")), "+$#,##0;-$#,##0;$#,##0");
        assert_eq!(signed(Some("#,##0;(#,##0);\"-\"")), "+#,##0;(#,##0);\"-\"");
        assert_eq!(signed(Some("[Red]0\";\"0")), "[Red]+0\";\"0;[Red]-0\";\"0;[Red]0\";\"0");
        assert_eq!(signed(Some("[$€-407]0")), "+[$€-407]0;-[$€-407]0;[$€-407]0");
        assert_eq!(signed(Some("[>9]0;0.0")), "[>9]0;0.0");
        assert_eq!(signed(Some("+0%;-0%;0%")), "+0%;-0%;0%");
        assert_eq!(signed(Some("0.0E+00")), "+0.0E+00;-0.0E+00;0.0E+00");
    }
}
