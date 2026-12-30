//! Small charts in cells. Excel keeps them beside its cells, in groups that share a look and can share
//! their ends. It has no bars among them, so those are data bars without a number.

use rust_xlsxwriter as xl;
use sheet_model::address::col_name;
use sheet_model::calc::{CellRef, RangeRef};
use sheet_model::spark::{Empty, Spark, SparkKind};
use sheet_model::{CellPos, CellRange, CellValue, Color, MAX_COLS, MAX_ROWS};
use sheet_trace::{Model, parse};

use crate::book::{Bar, End, Full, Sheet, Sparks};
use crate::xlsx::{ExportError, at0, number};

/// Of a line that says no width, in pixels, as on the page.
const WIDTH: f64 = 1.5;

/// What the file has of the small charts of a sheet, and what is different there.
#[derive(Default)]
pub struct Mapped {
    pub sparks: Vec<Sparks>,
    pub bars: Vec<Bar>,
    pub notes: Vec<String>,
}

/// What the charts need to know of the workbook beside their formulas.
pub struct Around<'a> {
    pub model: &'a Model<'a>,
    /// The name of each sheet in the file.
    pub titles: &'a [String],
    pub color: &'a dyn Fn(&Color) -> u32,
    /// Whether a person hid some rows or columns of a range. Those that a filter hides are not in a chart.
    pub is_hidden: &'a dyn Fn(RangeRef) -> bool,
}

/// One chart on its way into a group.
struct One {
    at: CellPos,
    data: RangeRef,
    scale: Option<RangeRef>,
    spark: Spark,
    /// Its formula as seen from its cell, which is the same for those that were filled from one another.
    kin: String,
    ends: Ends,
}

/// The least and the largest number.
type Ends = Option<(f64, f64)>;

pub fn map(around: &Around, sheet: u32, mut found: Vec<(CellPos, Spark)>) -> Mapped {
    let mut out = Mapped::default();
    let title = &around.titles[sheet as usize];
    let mut ready: Vec<One> = Vec::new();
    // Down each column, as most are filled.
    found.sort_by_key(|(at, _)| (at.col, at.row));
    for (at, spark) in found {
        let here = CellRef { sheet, cell: at };
        let locate = |text: &str| {
            around.model.graph.range(&parse(text).ok()?, here).map(|range| around.cut(range))
        };
        if spark.kind == SparkKind::Bar {
            let bar = around.bar(&spark, here, &locate, &mut out.notes);
            match out.bars.last_mut() {
                Some(last) if last.is_followed_by(&bar) => last.range.end = at,
                _ => out.bars.push(bar),
            }
            continue;
        }
        let Some(data) = locate(&spark.data) else {
            let why = "Excel takes only fixed cells for a sparkline";
            out.notes.push(format!("The sparkline in {title}!{at} is left out, because {why}."));
            continue;
        };
        if data.range.rows() > 1 && data.range.cols() > 1 {
            let why = "Excel draws one row or one column of cells";
            out.notes.push(format!("The sparkline in {title}!{at} is left out, because {why}."));
            continue;
        }
        if around.values(data).any(|v| matches!(v, CellValue::Text(_) | CellValue::Bool(_))) {
            out.notes.push(format!(
                "The sparkline in {title}!{at} draws a cell with a text in it. Excel draws it as zero, \
                 where the canvas leaves a gap."
            ));
        }
        let scale = spark.scale.as_deref().and_then(locate);
        let ends = around.ends(scale.unwrap_or(data));
        let kin = around.model.kinship(here);
        ready.push(One { at, data, scale, spark, kin, ends });
    }
    let runs = runs(ready, true);
    // What is alone in its column can be one of a row.
    let (alone, mut groups): (Vec<_>, Vec<_>) = runs.into_iter().partition(|run| run.len() == 1);
    let mut alone: Vec<One> = alone.into_iter().flatten().collect();
    alone.sort_by_key(|one| (one.at.row, one.at.col));
    groups.extend(self::runs(alone, false));
    groups.sort_by_key(|group| group[0].at);
    let mut fixed = Vec::new();
    for group in &groups {
        let sparks = around.group(group);
        let is_fixed = |end| matches!(end, End::Number(n) if n != 0.0);
        let spark = &group[0].spark;
        if group[0].scale.is_some()
            && (is_fixed(sparks.min) && spark.min.is_none()
                || is_fixed(sparks.max) && spark.max.is_none())
        {
            fixed.push(sparks.cells[0].0.to_string());
        }
        out.sparks.push(sparks);
    }
    if !fixed.is_empty() {
        let list = fixed.iter().take(5).cloned().collect::<Vec<_>>().join(", ");
        out.notes.push(format!(
            "{title}: the sparklines from {list} on share a scale with cells that they do not draw, which \
             Excel does not have. Their ends are the numbers of now."
        ));
    }
    out
}

/// Neighbours that draw neighbours in the same way. `down` is for those in a column, sorted that way.
fn runs(ready: Vec<One>, down: bool) -> Vec<Vec<One>> {
    let step = |at: CellPos| match down {
        true => CellPos::new(at.row + 1, at.col),
        false => CellPos::new(at.row, at.col + 1),
    };
    let next = |range: CellRange| CellRange::new(step(range.start), step(range.end));
    let mut out: Vec<Vec<One>> = Vec::new();
    for one in ready {
        let follows = |last: &One| {
            step(last.at) == one.at
                && last.kin == one.kin
                && last.scale == one.scale
                && last.data.sheet == one.data.sheet
                && next(last.data.range) == one.data.range
                // Each draws its own row, and the writer below us takes no single cells.
                && if down { one.data.range.cols() > 1 } else { one.data.range.rows() > 1 }
                && sign(last) == sign(&one)
        };
        match out.last_mut() {
            Some(run) if run.last().is_some_and(follows) => run.push(one),
            _ => out.push(vec![one]),
        }
    }
    out
}

/// Whether columns stand on zero, hang from it or do both. Excel would begin them at their least number,
/// and what a group says for one it says for all.
fn sign(one: &One) -> Option<bool> {
    let (low, high) = one.ends.filter(|_| one.spark.kind == SparkKind::Column)?;
    if low >= 0.0 { Some(true) } else { (high <= 0.0).then_some(false) }
}

impl Around<'_> {
    /// A range that goes to the end of the sheet, such as `2:2`, without the empty cells there.
    fn cut(&self, at: RangeRef) -> RangeRef {
        let (start, mut end) = (at.range.start, at.range.end);
        if end.row < MAX_ROWS && end.col < MAX_COLS {
            return at;
        }
        let last = self.filled(at).fold(start, |last, cell| {
            CellPos::new(last.row.max(cell.cell.row), last.col.max(cell.cell.col))
        });
        end = CellPos::new(end.row.min(last.row), end.col.min(last.col));
        RangeRef { range: CellRange::new(start, end), ..at }
    }

    fn filled(&self, at: RangeRef) -> impl Iterator<Item = CellRef> {
        self.model.graph.filled(at).chain(self.model.spilled(at).map(|(cell, _)| cell))
    }

    fn values(&self, at: RangeRef) -> impl Iterator<Item = CellValue> {
        let is_spark =
            |at: CellRef| self.model.graph.formula(at).is_some_and(|f| Spark::is(&f.text));
        self.filled(at).filter(move |at| !is_spark(*at)).map(|at| self.model.value(at))
    }

    fn ends(&self, at: RangeRef) -> Ends {
        self.values(at).fold(None, |ends, value| match value {
            CellValue::Number(n) if n.is_finite() => {
                let (low, high) = ends.unwrap_or((n, n));
                Some((low.min(n), high.max(n)))
            }
            _ => ends,
        })
    }

    fn group(&self, group: &[One]) -> Sparks {
        let One { spark, scale, ends, .. } = &group[0];
        let color = |color: &Option<Color>| color.as_ref().map(self.color);
        let usual = || {
            (self.color)(
                &self.model.kit.charts.palette.first().cloned().unwrap_or(Color::token("accent")),
            )
        };
        // One scale for the group is its own when all the numbers there are drawn.
        let is_own = scale.is_some_and(|scale| {
            let is_in = |one: &One| {
                one.data.sheet == scale.sheet
                    && scale.range.contains(one.data.range.start)
                    && scale.range.contains(one.data.range.end)
            };
            let is_number = |at: &CellRef| matches!(self.model.value(*at), CellValue::Number(_));
            let mut numbers = self.filled(scale).filter(is_number);
            group.iter().all(is_in)
                && numbers.all(|at| group.iter().any(|one| one.data.range.contains(at.cell)))
        });
        let (mut min, mut max) = match (scale, ends) {
            (Some(_), _) if is_own => (End::Shared, End::Shared),
            (Some(_), Some((low, high))) if low < high => (End::Number(*low), End::Number(*high)),
            _ => (End::Own, End::Own),
        };
        match sign(&group[0]) {
            Some(true) => min = End::Number(0.0),
            Some(false) => max = End::Number(0.0),
            None => {}
        }
        min = spark.min.map_or(min, End::Number);
        max = spark.max.map_or(max, End::Number);
        if spark.kind == SparkKind::WinLoss {
            (min, max) = (End::Own, End::Own);
        }
        let danger = (spark.kind == SparkKind::WinLoss).then(|| Color::token("danger"));
        let title = |sheet: u32| self.titles[sheet as usize].clone();
        Sparks {
            cells: group
                .iter()
                .map(|one| (one.at, title(one.data.sheet), one.data.range))
                .collect(),
            kind: spark.kind,
            color: color(&spark.color).unwrap_or_else(usual),
            negative: color(&spark.negative.clone().or(danger)),
            high: color(&spark.high),
            low: color(&spark.low),
            first: color(&spark.first),
            last: color(&spark.last),
            markers: color(&spark.markers).filter(|_| spark.kind == SparkKind::Line),
            // Excel measures lines in points.
            width: spark.width.unwrap_or(WIDTH) * 0.75,
            min,
            max,
            empty: spark.empty,
            axis: spark.axis,
            right_to_left: spark.right_to_left,
            show_hidden: group.iter().any(|one| (self.is_hidden)(one.data)),
        }
    }

    fn bar(
        &self,
        spark: &Spark,
        at: CellRef,
        locate: &dyn Fn(&str) -> Option<RangeRef>,
        notes: &mut Vec<String>,
    ) -> Bar {
        let color = spark.color.clone();
        let color = color.or_else(|| self.model.kit.charts.palette.first().cloned());
        let whole = spark.scale.as_deref().map(|text| (text, locate(text)));
        let full = match whole {
            None => Full::Number(spark.max.unwrap_or(1.0)),
            Some((_, Some(cell))) if cell.sheet == at.sheet => Full::Cells(cell.range),
            Some((text, cell)) => {
                let number = |sheet, cell| match self.model.value(CellRef { sheet, cell }) {
                    CellValue::Number(n) => Some(n),
                    _ => None,
                };
                let cells = cell.into_iter().flat_map(|own| {
                    own.range.cells().filter_map(move |cell| number(own.sheet, cell))
                });
                let most = cells.fold(f64::NEG_INFINITY, f64::max);
                notes.push(format!(
                    "The bar in {}!{} is full at the number that {text} has now, because Excel takes a cell \
                     of the same sheet for that.",
                    self.titles[at.sheet as usize], at.cell
                ));
                Full::Number(if most > 0.0 && most.is_finite() { most } else { 1.0 })
            }
        };
        let color = (self.color)(&color.unwrap_or_else(|| Color::token("accent")));
        Bar { range: CellRange::cell(at.cell), color, full }
    }
}

impl Bar {
    fn is_followed_by(&self, next: &Bar) -> bool {
        let (end, at) = (self.range.end, next.range.start);
        (self.color, self.full) == (next.color, next.full)
            && (end.row + 1, end.col) == (at.row, at.col)
    }
}

pub fn write(out: &mut xl::Worksheet, sheet: &Sheet) -> Result<(), ExportError> {
    for one in &sheet.sparks {
        let (Some(first), Some(last)) = (one.cells.first(), one.cells.last()) else { continue };
        let ((row, col), (last_row, last_col)) = (at0(first.0), at0(last.0));
        let ((from, left), (to, right)) = (at0(first.2.start), at0(last.2.end));
        let mut spark = xl::Sparkline::new()
            .set_range((first.1.as_str(), from, left, to, right))
            .set_column_order(last_col > col)
            .set_type(match one.kind {
                SparkKind::Column => xl::SparklineType::Column,
                SparkKind::WinLoss => xl::SparklineType::WinLose,
                SparkKind::Line | SparkKind::Bar => xl::SparklineType::Line,
            })
            .set_sparkline_color(one.color)
            .set_line_weight(one.width)
            .show_axis(one.axis)
            .set_right_to_left(one.right_to_left)
            .show_hidden_data(one.show_hidden)
            .show_empty_cells_as(match one.empty {
                Empty::Gap => xl::ChartEmptyCells::Gaps,
                Empty::Zero => xl::ChartEmptyCells::Zero,
                Empty::Join => xl::ChartEmptyCells::Connected,
            });
        if let Some(color) = one.negative {
            spark = spark.show_negative_points(true).set_negative_points_color(color);
        }
        if let Some(color) = one.markers {
            spark = spark.show_markers(true).set_markers_color(color);
        }
        if let Some(color) = one.first {
            spark = spark.show_first_point(true).set_first_point_color(color);
        }
        if let Some(color) = one.last {
            spark = spark.show_last_point(true).set_last_point_color(color);
        }
        if let Some(color) = one.high {
            spark = spark.show_high_point(true).set_high_point_color(color);
        }
        if let Some(color) = one.low {
            spark = spark.show_low_point(true).set_low_point_color(color);
        }
        spark = match one.min {
            End::Own => spark,
            End::Shared => spark.set_group_min(true),
            End::Number(n) => spark.set_custom_min(n),
        };
        spark = match one.max {
            End::Own => spark,
            End::Shared => spark.set_group_max(true),
            End::Number(n) => spark.set_custom_max(n),
        };
        match one.cells.len() {
            1 => out.add_sparkline(row, col, &spark)?,
            _ => out.add_sparkline_group(row, col, last_row, last_col, &spark)?,
        };
    }
    for bar in &sheet.bars {
        use xl::ConditionalFormatType::{Formula, Number};
        let rule = xl::ConditionalFormatDataBar::new()
            .set_fill_color(bar.color)
            .set_solid_fill(true)
            .set_border_off(true)
            .set_bar_only(true)
            .set_minimum(Number, 0);
        let rule = match bar.full {
            Full::Number(n) => rule.set_maximum(Number, xl::Formula::new(number(n))),
            Full::Cells(range) => {
                let held = |at: CellPos| format!("${}${}", col_name(at.col), at.row);
                let text = match range.start == range.end {
                    true => held(range.start),
                    false => format!("MAX({}:{})", held(range.start), held(range.end)),
                };
                rule.set_maximum(Formula, xl::Formula::new(text))
            }
        };
        let ((row, col), (last_row, last_col)) = (at0(bar.range.start), at0(bar.range.end));
        out.add_conditional_format(row, col, last_row, last_col, &rule)?;
    }
    Ok(())
}
