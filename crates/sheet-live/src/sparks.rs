//! The small charts of a sheet's cells, from what their `SPARKLINE` formulas read.

use std::collections::{BTreeMap, HashMap};

use serde::Serialize;
use sheet_model::calc::{CellRef, RangeRef};
use sheet_model::cells::Content;
use sheet_model::spark::{Empty, Spark, SparkKind};
use sheet_model::{CellPos, CellRange, CellValue, Color, MAX_COLS, MAX_ROWS};

use crate::chart::{self, LeftOut};
use crate::session::Session;

/// With more points than this, each stretch of them keeps its lowest and its highest. A cell has fewer
/// pixels than that.
const MOST: usize = 240;

/// In a range with more cells than this, blank ones at the end take no room.
const MOST_BLANK: u64 = 10_000;

/// A small chart, ready to draw at any size. `CellSpark` in `grid/src/model.ts`, where `sparkShapes` in
/// `marks.ts` draws it. `draw_spark` in `draw.rs` does the same.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Drawn {
    pub kind: Shape,
    /// Where each point is, from 0 at the bottom to 1 at the top. For a bar, how full it is.
    pub values: Vec<Option<f64>>,
    /// Where columns grow from.
    pub base: f64,
    /// Whether there is a line at the base.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub axis: bool,
    pub color: Color,
    /// Of a line, in pixels.
    pub width: f64,
    /// The points that have a dot, or a column of another colour.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub marks: Vec<(usize, Color)>,
    /// For those who do not see it.
    pub words: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Shape {
    Line,
    Columns,
    Bar,
}

impl Session {
    /// The small charts in the cells of a range.
    pub fn sparks(&self, sheet: &str, range: CellRange) -> BTreeMap<CellPos, Drawn> {
        let mut out = BTreeMap::new();
        let Some(index) = self.index(sheet).filter(|_| self.calc_problem().is_none()) else {
            return out;
        };
        let mut scales = Scales::new();
        for (pos, line) in self.cells(sheet).range(range.start..=range.end) {
            let Content::Formula(formula) = &line.content else { continue };
            if !range.contains(*pos) {
                continue;
            }
            if let Some(Ok(spark)) = Spark::read(formula)
                && let Some(drawn) =
                    self.spark(&spark, CellRef { sheet: index, cell: *pos }, &mut scales)
            {
                out.insert(*pos, drawn);
            }
        }
        out
    }

    fn spark(&self, spark: &Spark, at: CellRef, scales: &mut Scales) -> Option<Drawn> {
        // An error shows as one.
        let own = self.value_at(at);
        if matches!(own, CellValue::Error { .. }) {
            return None;
        }
        let read = self.reads(at);
        let scale = spark.scale.as_ref().and_then(|text| self.scale(text, at, &read));
        let color = |own: &Option<Color>| own.clone().unwrap_or_else(|| self.spark_color());
        let ends = |numbers: &mut dyn Iterator<Item = (usize, f64)>| {
            numbers.fold(None, |ends: Option<((usize, f64), (usize, f64))>, one| {
                let (low, high) = ends.unwrap_or((one, one));
                Some((
                    if one.1 < low.1 { one } else { low },
                    if one.1 > high.1 { one } else { high },
                ))
            })
        };
        if spark.kind == SparkKind::Bar {
            let whole = match scale {
                // The largest number there. Next to an error nobody knows it.
                Some(scale) => {
                    let all = self.ends(scale, at, scales);
                    all.ends.filter(|_| !all.has_error)?.1
                }
                None => spark.max.unwrap_or(1.0),
            };
            // A share of nothing, or of less than that, is no share.
            let part = number(&own).filter(|_| whole > 0.0)? / whole;
            let part = if part.is_finite() { part.clamp(0.0, 1.0) } else { return None };
            return Some(Drawn {
                kind: Shape::Bar,
                values: vec![Some(part)],
                color: color(&spark.color),
                base: 0.0,
                axis: false,
                width: 0.0,
                marks: Vec::new(),
                words: format!("bar at {}%", (part * 100.0).round()),
            });
        }
        let data = *read.first()?;
        let mut cells = self.spark_cells(data, at);
        if spark.right_to_left {
            cells.reverse();
        }
        let shown = |at: usize| {
            let sheet = self.sheet_at(data.sheet).unwrap_or_default();
            cells.get(at).map(|(pos, _)| self.shown(sheet, *pos).text).unwrap_or_default()
        };
        let mut values: Vec<Option<f64>> = cells
            .iter()
            .map(|(_, value)| match (value, spark.empty) {
                (CellValue::Blank, Empty::Zero) => Some(0.0),
                (value, _) => number(value),
            })
            .collect();
        let known = |values: &[Option<f64>]| {
            let known = values.iter().enumerate().filter_map(|(at, v)| Some((at, (*v)?)));
            known.collect::<Vec<_>>()
        };
        let all = known(&values);
        let (low, high) = ends(&mut all.iter().copied())?;
        let (first, last) = (all[0].0, all[all.len() - 1].0);
        let words = format!(
            "{} of {} from {} to {}, the {} is {}",
            match spark.kind {
                SparkKind::Line => "line",
                SparkKind::Column => "columns",
                _ => "wins and losses",
            },
            if all.len() == 1 { "1 number".into() } else { format!("{} numbers", all.len()) },
            shown(low.0),
            shown(high.0),
            if spark.right_to_left { "first" } else { "last" },
            shown(last)
        );

        // Whichever is most telling comes last, and wins.
        let mut marks: BTreeMap<usize, Color> = BTreeMap::new();
        if spark.kind == SparkKind::Line
            && let Some(color) = &spark.markers
        {
            marks.extend(all.iter().map(|(at, _)| (*at, color.clone())));
        }
        let danger = (spark.kind == SparkKind::WinLoss).then(|| Color::token("danger"));
        if let Some(color) = spark.negative.as_ref().or(danger.as_ref()) {
            marks.extend(all.iter().filter(|(_, v)| *v < 0.0).map(|(at, _)| (*at, color.clone())));
        }
        for (color, at) in [(&spark.first, first), (&spark.last, last)] {
            marks.extend(color.clone().map(|color| (at, color)));
        }
        for (color, end) in [(&spark.low, low.1), (&spark.high, high.1)] {
            if let Some(color) = color {
                let same = all.iter().filter(|(_, value)| *value == end);
                marks.extend(same.map(|(at, _)| (*at, color.clone())));
            }
        }

        let (mut bottom, mut top) = (low.1, high.1);
        if let Some(scale) = scale {
            (bottom, top) = self.ends(scale, at, scales).ends.unwrap_or((bottom, top));
        }
        let is_line = spark.kind == SparkKind::Line;
        if !is_line {
            // The height of a column is its value, so it starts at zero.
            (bottom, top) = (bottom.min(0.0), top.max(0.0));
        }
        (bottom, top) = (spark.min.unwrap_or(bottom), spark.max.unwrap_or(top));
        if spark.kind == SparkKind::WinLoss {
            (bottom, top) = (-1.0, 1.0);
            values.iter_mut().flatten().for_each(|v| *v = if *v == 0.0 { 0.0 } else { v.signum() });
        }
        let place = |value: f64| match top > bottom {
            // Halves, as the difference of two very large numbers has no number.
            true => ((value / 2.0 - bottom / 2.0) / (top / 2.0 - bottom / 2.0)).clamp(0.0, 1.0),
            false => 0.5,
        };
        if spark.empty == Empty::Join && is_line {
            join(&mut values);
        }
        let (values, marks) = thin(values, marks);
        let base = place(0.0);
        let flat = !is_line && top <= bottom;
        Some(Drawn {
            kind: if is_line { Shape::Line } else { Shape::Columns },
            values: values.into_iter().map(|v| v.map(place)).collect(),
            base: if flat { 0.0 } else { base },
            axis: spark.axis && bottom <= 0.0 && top >= 0.0,
            color: color(&spark.color),
            width: spark.width.unwrap_or(1.5),
            marks,
            words,
        })
    }

    /// The cells of a scale. The data of a bar can read any number of cells before them, and what a formula
    /// names twice is listed once in `read`.
    fn scale(&self, text: &str, at: CellRef, read: &[RangeRef]) -> Option<RangeRef> {
        if let Ok(range) = text.parse::<CellRange>() {
            return Some(RangeRef { sheet: at.sheet, range });
        }
        match chart::cells(self, text) {
            Ok(found) => Some(RangeRef { sheet: self.index(&found.sheet)?, range: found.range }),
            Err(_) => read.last().copied(),
        }
    }

    /// The least and the largest number of a scale, worked out once for all the charts that share it.
    fn ends(&self, scale: RangeRef, at: CellRef, scales: &mut Scales) -> Ends {
        *scales.entry(scale).or_insert_with(|| {
            let cells = self.spark_cells(scale, at);
            let numbers = cells.iter().filter_map(|(_, value)| number(value));
            Ends {
                ends: numbers.fold(None, |ends, n| {
                    let (low, high) = ends.unwrap_or((n, n));
                    Some((low.min(n), high.max(n)))
                }),
                has_error: cells.iter().any(|(_, value)| matches!(value, CellValue::Error { .. })),
            }
        })
    }

    /// What charts draw their first series in.
    fn spark_color(&self) -> Color {
        self.kit().charts.palette.first().cloned().unwrap_or_else(|| Color::token("accent"))
    }

    /// The cells of a range in reading order, without those that a filter leaves out. One that goes to the
    /// end of the sheet stops at the last cell that has something, and so does a very large one. The chart's
    /// own cell, which a whole row can have in it, counts as blank.
    fn spark_cells(&self, at: RangeRef, own: CellRef) -> Vec<(CellPos, CellValue)> {
        let Some(sheet) = self.sheet_at(at.sheet) else { return Vec::new() };
        let Some(used) = self.used(sheet) else { return Vec::new() };
        let (start, mut end) = (at.range.start, at.range.end);
        let is_open = end.row >= MAX_ROWS
            || end.col >= MAX_COLS
            || u64::from(at.range.rows()) * u64::from(at.range.cols()) > MOST_BLANK;
        if is_open {
            end = CellPos::new(end.row.min(used.end.row), end.col.min(used.end.col));
        }
        if end.row < start.row || end.col < start.col {
            return Vec::new();
        }
        let rows = LeftOut::of(self, sheet);
        let mut out: Vec<_> = crate::aside::cells(CellRange::new(start, end))
            .filter(|pos| !rows.has(pos.row))
            .map(|pos| match (CellRef { sheet: at.sheet, cell: pos }) == own {
                true => (pos, CellValue::Blank),
                false => (pos, self.value(sheet, pos)),
            })
            .collect();
        if is_open {
            let last = out.iter().rposition(|(_, value)| *value != CellValue::Blank);
            out.truncate(last.map_or(0, |last| last + 1));
        }
        out
    }
}

/// The ends that several charts share, by the cells they come from.
type Scales = HashMap<RangeRef, Ends>;

#[derive(Clone, Copy)]
struct Ends {
    ends: Option<(f64, f64)>,
    has_error: bool,
}

/// Numbers so large that sums of them would have no number are not drawn, as in charts.
fn number(value: &CellValue) -> Option<f64> {
    match value {
        CellValue::Number(n) if n.abs() <= 1e300 => Some(*n),
        _ => None,
    }
}

/// Puts points on the straight line between the numbers on both sides of a gap.
fn join(values: &mut [Option<f64>]) {
    let known: Vec<(usize, f64)> =
        values.iter().enumerate().filter_map(|(at, v)| Some((at, (*v)?))).collect();
    for pair in known.windows(2) {
        let ((from, a), (to, b)) = (pair[0], pair[1]);
        for (step, value) in values[from + 1..to].iter_mut().enumerate() {
            *value = Some(a + (b - a) * (step + 1) as f64 / (to - from) as f64);
        }
    }
}

type Marks = BTreeMap<usize, Color>;

/// Fewer points in the same shape. A colour belongs to its own number, so it goes when that does. The first
/// and the last number always stay.
fn thin(values: Vec<Option<f64>>, marks: Marks) -> (Vec<Option<f64>>, Vec<(usize, Color)>) {
    if values.len() <= MOST {
        return (values, marks.into_iter().collect());
    }
    let size = values.len().div_ceil(MOST / 2);
    let mut kept: Vec<usize> = Vec::new();
    for (n, part) in values.chunks(size).enumerate() {
        let known = || part.iter().enumerate().filter_map(|(at, v)| Some((at, (*v)?)));
        let low = known().min_by(|a, b| a.1.total_cmp(&b.1)).map_or(0, |(at, _)| at);
        let high = known().max_by(|a, b| a.1.total_cmp(&b.1)).map_or(0, |(at, _)| at);
        kept.extend([low.min(high), low.max(high)].map(|at| n * size + at));
    }
    kept.extend(values.iter().position(Option::is_some));
    kept.extend(values.iter().rposition(Option::is_some));
    kept.sort_unstable();
    kept.dedup();
    let marks =
        marks.into_iter().filter_map(|(at, color)| Some((kept.binary_search(&at).ok()?, color)));
    (kept.iter().map(|at| values[*at]).collect(), marks.collect())
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};
    use sheet_kit::{SheetKit, Theme};
    use yrs::{Doc, Transact};

    use super::*;
    use crate::draw::{Options, picture};
    use crate::session::tests::files;
    use crate::target;
    use crate::wire::{self, Wire};

    const TRIPS: &str = "A1 2\nB1 4\nC1 3\nD1 8\nE1 6\nA2 -2\nB2 0\nC2 5\nE2 =1/0\n";

    fn session(cells: &str, parts: &[(&str, Value)]) -> Session {
        let book = json!({"version": 1, "name": "Trips", "sheets": [{"id": "plan"}],
            "names": [{"name": "Week", "ref": "Plan!$A$1:$E$1"}]});
        let mut files = files(&[("plan", &format!("# sheet: Plan\n{cells}"))], book);
        files.parts.extend(parts.iter().map(|(path, part)| (path.to_string(), part.clone())));
        let doc = Doc::new();
        wire::write(&mut doc.transact_mut(), &Wire::changes(&Wire::default(), &files.wire()));
        let mut session =
            Session::new("t", SheetKit::neutral(), Box::new(sheet_calc::Engine::new()));
        session.sync(&doc);
        assert_eq!(session.calc_problem(), None);
        session
    }

    /// The chart that a formula in G1 draws beside `TRIPS`.
    fn drawn(formula: &str) -> Option<Drawn> {
        let session = session(&format!("{TRIPS}G1 {formula}\n"), &[]);
        session.sparks("plan", "G1".parse().unwrap()).remove(&"G1".parse().unwrap())
    }

    fn one(formula: &str) -> Drawn {
        drawn(formula).unwrap_or_else(|| panic!("{formula} draws nothing"))
    }

    #[test]
    fn a_line_runs_from_the_lowest_to_the_highest() {
        // A whole row has the chart itself in it, which is no point of the line.
        for formula in ["=SPARKLINE(A1:E1)", "=sparkline(Week)", "=SPARKLINE(1:1)"] {
            let line = one(formula);
            let third = 1.0 / 3.0;
            let near: Vec<f64> = line.values.iter().map(|v| v.unwrap()).collect();
            for (got, want) in near.iter().zip([0.0, third, third / 2.0, 1.0, third * 2.0]) {
                assert!((got - want).abs() < 1e-9, "{near:?}");
            }
            assert_eq!((line.kind, line.width), (Shape::Line, 1.5));
            assert_eq!(line.words, "line of 5 numbers from 2 to 8, the last is 6");
        }
        assert_eq!(one("=SPARKLINE(A1:A1)").values, [Some(0.5)]);
    }

    #[test]
    fn columns_start_at_zero() {
        let up = one("=SPARKLINE(A1:E1,{\"charttype\",\"column\"})");
        assert_eq!((up.kind, up.base, up.values[0]), (Shape::Columns, 0.0, Some(0.25)));
        let both = one(
            "=SPARKLINE(A2:C2,{\"charttype\",\"column\";\"negcolor\",\"danger\";\"axis\",TRUE})",
        );
        assert!((both.base - 2.0 / 7.0).abs() < 1e-9 && both.axis);
        assert_eq!(both.marks, [(0, Color::token("danger"))]);
        let won = one("=SPARKLINE(A2:C2,{\"charttype\",\"winloss\"})");
        assert_eq!((won.base, won.values), (0.5, vec![Some(0.0), Some(0.5), Some(1.0)]));
        assert_eq!(won.marks, [(0, Color::token("danger"))]);
        // Nothing but zeros has no height.
        let none = one("=SPARKLINE(B2:B2,{\"charttype\",\"column\"})");
        assert_eq!(none.values, [Some(0.5)]);
    }

    #[test]
    fn an_error_is_a_gap_and_a_blank_is_what_the_formula_says() {
        let gaps = |options: &str| one(&format!("=SPARKLINE(A2:E2,{options})")).values;
        assert_eq!(gaps("")[3..], [None, None]);
        assert_eq!(gaps("{\"empty\",\"zero\"}")[3], Some(2.0 / 7.0));
        let joined = one("=SPARKLINE(A3:C3,{\"empty\",\"ignore\"})".replace('3', "2").as_str());
        assert_eq!(joined.values.len(), 3);
        // Months to come keep their room, but not those of a whole row.
        assert_eq!(one("=SPARKLINE(A1:F1)").values.len(), 6);
        let zeros = one("=SPARKLINE(A1:F1,{\"empty\",\"zero\"})");
        assert_eq!(zeros.values[5], Some(0.0));
        // Text has no number either, and no numbers at all draw nothing.
        assert_eq!(drawn("=SPARKLINE(E2:E2)"), None);
        assert_eq!(drawn("=SPARKLINE(A9:E9)"), None);
        let mut row = [Some(1.0), None, None, Some(4.0), None];
        join(&mut row);
        assert_eq!(row, [Some(1.0), Some(2.0), Some(3.0), Some(4.0), None]);
    }

    #[test]
    fn ends_can_be_set_or_shared() {
        assert_eq!(one("=SPARKLINE(A1:E1,{\"ymin\",0;\"ymax\",16})").values[3], Some(0.5));
        let shared = one("=SPARKLINE(A1:E1,,A1:E2)");
        assert_eq!((shared.values[0], shared.values[3]), (Some(0.4), Some(1.0)));
        assert_eq!(one("=SPARKLINE(A1:E1,,A1:E1)").values[3], Some(1.0));
    }

    #[test]
    fn an_error_in_a_shared_scale_hides_bars_and_not_lines() {
        let bar = "=SPARKLINE(A2,{\"charttype\",\"bar\"},$A$2:$E$2)";
        let line = "=SPARKLINE(A2:C2,,$A$2:$E$2)";
        for (first, second) in [(bar, line), (line, bar)] {
            let session = session(&format!("{TRIPS}G1 {first}\nG2 {second}\n"), &[]);
            let found = session.sparks("plan", "G1:G2".parse().unwrap());
            let kinds: Vec<_> = found.values().map(|one| one.kind).collect();
            assert_eq!(kinds, [Shape::Line]);
        }
    }

    #[test]
    fn some_points_stand_out() {
        let marked = one("=SPARKLINE(A1:E1,{\"lastcolor\",\"accent\";\"highcolor\",\"success\"})");
        let (accent, success) = (Color::token("accent"), Color::token("success"));
        assert_eq!(marked.marks, [(3, success), (4, accent.clone())]);
        let turned = one("=SPARKLINE(A1:E1,{\"firstcolor\",\"accent\";\"rtl\",TRUE})");
        assert_eq!((turned.values[1], &turned.marks[..]), (Some(1.0), &[(0, accent)][..]));
        assert!(turned.words.ends_with("the first is 2"), "{}", turned.words);
    }

    #[test]
    fn a_bar_is_a_number_that_others_can_use() {
        let bar = one("=SPARKLINE(A1/D1,{\"charttype\",\"bar\"})");
        assert_eq!((bar.kind, &bar.values[..]), (Shape::Bar, &[Some(0.25)][..]));
        assert_eq!(bar.words, "bar at 25%");
        assert_eq!(one("=SPARKLINE(A1,{\"charttype\",\"bar\"},D1)").values, [Some(0.25)]);
        assert_eq!(one("=SPARKLINE(D1,{\"charttype\",\"bar\";\"max\",4})").values, [Some(1.0)]);
        // The scale is the scale, however many cells the number reads and whatever they are.
        let own = "=SPARKLINE(B1/D1,{\"charttype\",\"bar\"}";
        assert_eq!(one(&format!("{own},$A$1:$B$1)")).values, [Some(0.125)]);
        assert_eq!(one(&format!("{own},Plan!B1)")).values, [Some(0.125)]);
        // Nobody can tell a share of less than nothing.
        assert_eq!(drawn("=SPARKLINE(A2,{\"charttype\",\"bar\"},A2)"), None);
        let session = session(
            &format!("{TRIPS}G1 =SPARKLINE(A1/D1,{{\"charttype\",\"bar\"}})\nG2 =G1*2\n"),
            &[],
        );
        assert_eq!(session.value("plan", "G2".parse().unwrap()), CellValue::Number(0.5));
    }

    #[test]
    fn a_formula_that_cannot_draw_shows_an_error() {
        let session = session(
            "A1 1\nB1 =SPARKLINE(#REF!)\nB2 =SPARKLINE(Nothing)\nB3 =SPARKLINE(A1,{\"charttype\",\"pie\"})\n\
             B4 =1+SPARKLINE(A1)\n",
            &[],
        );
        let shown = |at: &str| session.shown("plan", at.parse().unwrap()).text;
        assert_eq!(["B1", "B2", "B3", "B4"].map(shown), ["#REF!", "#NAME?", "#VALUE!", "#NAME?"]);
        assert!(session.sparks("plan", "A1:B9".parse().unwrap()).is_empty());
    }

    #[test]
    fn a_column_of_a_table_draws_its_own_rows_without_the_hidden_ones() {
        let table = json!({"version": 1, "name": "Trips", "ref": "Plan!A1:C4", "columns": ["Jan", "Feb", "Trend"]});
        let hidden =
            json!({"version": 1, "rows": [{"range": "3", "hidden": true, "filtered": true}]});
        let session = session(
            "A1 Jan\nB1 Feb\nC1 Trend\nA2 1\nB2 2\nA3 9\nB3 8\nA4 4\nB4 3\n\
             C2 =SPARKLINE(Trips[@[Jan]:[Feb]])  fill:C2:C4\nE1 =SPARKLINE(A2:A4)\n",
            &[("tables/trips.json", table), ("sheets/plan.json", hidden)],
        );
        let sparks = session.sparks("plan", "A1:E4".parse().unwrap());
        let values = |at: &str| sparks[&at.parse().unwrap()].values.clone();
        assert_eq!(values("C2"), [Some(0.0), Some(1.0)]);
        assert_eq!(values("C4"), [Some(1.0), Some(0.0)]);
        assert_eq!(values("E1"), [Some(0.0), Some(1.0)]);
    }

    #[test]
    fn many_points_keep_their_shape() {
        let mut cells: String = (1..=3000)
            .map(|row| format!("A{row} {}\n", if row == 1500 { 500 } else { row % 7 }))
            .collect();
        cells.push_str("C1 =SPARKLINE(A:A,{\"highcolor\",\"accent\"})\n");
        let session = session(&cells, &[]);
        let spark = session.sparks("plan", "C1".parse().unwrap()).remove(&"C1".parse().unwrap());
        let spark = spark.unwrap();
        assert!(spark.values.len() <= MOST + 2, "{}", spark.values.len());
        let [(at, _)] = spark.marks[..] else { panic!("one is the highest") };
        assert_eq!(spark.values[at], Some(1.0));
    }

    #[test]
    fn a_colour_stays_with_its_own_number() {
        let values: Vec<_> = (0..300).map(|n| Some(if n % 2 == 0 { -1.0 } else { 1.0 })).collect();
        let danger = Color::token("danger");
        let mut marks: Marks = (0..300).step_by(2).map(|n| (n, danger.clone())).collect();
        marks.insert(299, Color::token("accent"));
        let (kept, marks) = thin(values, marks);
        for (at, value) in kept.iter().enumerate() {
            let is_marked = marks.iter().any(|(own, color)| *own == at && *color == danger);
            assert_eq!(is_marked, *value == Some(-1.0), "{at}");
        }
        assert_eq!(marks.last(), Some(&(kept.len() - 1, Color::token("accent"))));
    }

    #[test]
    fn a_picture_draws_it_in_its_cell() {
        let session = session(
            &format!(
                "{TRIPS}G1 =SPARKLINE(A1:E1,{{\"lastcolor\",\"danger\"}})\n\
                 G2 =SPARKLINE(A2:C2,{{\"charttype\",\"column\"}})\n\
                 G3 =SPARKLINE(A1/D1,{{\"charttype\",\"bar\"}})\n"
            ),
            &[],
        );
        let at = target::resolve(&session, "Plan!G1:G3").unwrap();
        let measure = |text: &str, _: bool, size: f64| text.len() as f64 * size * 0.6;
        let options = Options {
            theme: Theme::Light,
            most_width: 400.0,
            most_height: 400.0,
            measure: &measure,
        };
        let svg = picture(&session, &at, &options).svg;
        assert_eq!(svg.matches("<circle").count(), 1);
        assert_eq!(svg.matches("fill-opacity=\"0.16\"").count(), 1);
        // The number of the bar is not written.
        assert!(!svg.contains("0.25<"), "{svg}");
    }
}
