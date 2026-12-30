//! Changes to a chart that is there: its kind, its title, its colors and the cells it draws.

use std::cmp::Ordering;

use serde::{Deserialize, Deserializer};
use serde_json::{Map as Json, Value, json};
use sheet_kit::Theme;
use sheet_model::files::{
    Axes, Axis, AxisSide, Chart, ChartKind, Legend, Series, SeriesKind, SeriesName, Way,
};
use sheet_model::numfmt::NumberFormat;
use sheet_model::style::Color;
use sheet_model::{CellPos, CellRange, CellValue};

use crate::chart;
use crate::page::{Rect, parts_of};
use crate::session::{Refused, Session};
use crate::sketch;
use crate::target::Target;

/// What changes, as `NewChart` in `grid/src/model.ts`. What is left out stays.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Rechart {
    #[serde(default)]
    kind: Option<ChartKind>,
    /// Without any words, the chart has no title.
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    color: Option<OneColor>,
    /// Whether the values are written beside what is drawn.
    #[serde(default)]
    labels: Option<bool>,
    /// The cells it draws instead, on the sheet that it is on.
    #[serde(default)]
    range: Option<Rect>,
    /// Other blocks of cells that it draws beside `range`.
    #[serde(default)]
    more: Vec<Rect>,
    /// Makes a series of what was along the axis, and the other way around.
    #[serde(default)]
    flip: bool,
    /// The colour of one slice of a pie, counted from 0.
    #[serde(default)]
    slice: Option<OneSlice>,
    /// Where the legend is, or `automatic`.
    #[serde(default)]
    legend: Option<Place>,
    #[serde(default)]
    axis: Option<OneAxis>,
    #[serde(default)]
    series: Option<OneSeries>,
    /// Whether a bar of a waterfall is a total, and not a step.
    #[serde(default)]
    total: Option<OneTotal>,
    /// The direction that is good, for a waterfall and for columns that are coloured by their sign.
    #[serde(default)]
    good: Option<OneWay>,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
enum OneWay {
    Up,
    Down,
    /// Columns have one colour.
    None,
}

#[derive(Clone, Copy, Debug, Deserialize)]
struct OneTotal {
    /// The bar, counted from 0.
    at: usize,
    on: bool,
}

/// How one series is drawn, counted from 0. What is left out stays.
#[derive(Clone, Copy, Debug, Deserialize)]
struct OneSeries {
    at: usize,
    #[serde(default, rename = "as")]
    drawn_as: Option<SeriesKind>,
    /// Whether it is read on a scale of its own, on the right.
    #[serde(default)]
    right: Option<bool>,
}

#[derive(Clone, Debug, Deserialize)]
struct OneSlice {
    at: u32,
    color: Option<Color>,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Place {
    Automatic,
    None,
    Top,
    Right,
    Bottom,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Which {
    Category,
    Value,
    Right,
}

/// What changes about an axis. An end that is null is the chart's to choose.
#[derive(Clone, Debug, Deserialize)]
struct OneAxis {
    which: Which,
    #[serde(default)]
    title: Option<String>,
    #[serde(default, deserialize_with = "given")]
    min: Option<Option<f64>>,
    #[serde(default, deserialize_with = "given")]
    max: Option<Option<f64>>,
}

/// Tells null from what is not there.
fn given<'de, D: Deserializer<'de>>(from: D) -> Result<Option<Option<f64>>, D::Error> {
    Option::deserialize(from).map(Some)
}

/// The color of one series, counted from 0. Without one, the kit gives it.
#[derive(Clone, Debug, Deserialize)]
struct OneColor {
    series: usize,
    color: Option<Color>,
}

/// What the page shows of a chart beside its picture, as `ChartInfo` in `grid/src/model.ts`.
pub(crate) fn info(session: &Session, chart: &Chart) -> Value {
    let named = |name: &Option<SeriesName>| {
        name.as_ref().and_then(|name| chart::words(session, name).ok()).unwrap_or_default()
    };
    let series = chart.series.iter().map(|s| {
        let right = s.axis == Some(AxisSide::Secondary);
        let mut one = json!({ "name": named(&s.name), "color": s.color });
        if chart.kind == ChartKind::Combo {
            one["as"] = json!(s.drawn_as.unwrap_or(SeriesKind::Column));
        }
        if right && has_right(chart.kind) {
            one["right"] = true.into();
        }
        one
    });
    let axis = |which: fn(&Axes) -> &Option<Axis>| {
        let own = chart.axes.as_ref().and_then(|axes| which(axes).as_ref());
        own.map(|own| json!({ "title": own.title, "min": own.min, "max": own.max }))
    };
    let mut info = json!({
        "kind": chart.kind,
        "title": chart.title,
        "labels": chart.series.iter().all(|s| s.labels),
        "someLabels": chart.series.iter().any(|s| s.labels),
        "series": series.collect::<Vec<_>>(),
        "reads": reads(session, chart),
    });
    let slices = chart.series.first().map(|s| &s.slices).filter(|slices| !slices.is_empty());
    let more = [
        ("slices", slices.map(|slices| json!(slices))),
        ("legend", chart.legend.map(|legend| json!(legend))),
        ("category", axis(|axes| &axes.category)),
        ("value", axis(|axes| &axes.value)),
        ("right", axis(|axes| &axes.secondary)),
        ("percent", is_percent(session, chart).then_some(json!(true))),
        ("steps", steps(session, chart)),
        ("good", chart.series.first().and_then(|s| s.good).map(|good| json!(good))),
    ];
    for (key, value) in more {
        if let Some(value) = value {
            info[key] = value;
        }
    }
    info
}

/// Beyond this many bars, which of them are totals is chosen in the chart's file.
const MOST_STEPS: usize = 40;

/// The bars of a waterfall by their names, and which of them are totals.
fn steps(session: &Session, chart: &Chart) -> Option<Value> {
    if chart.kind != ChartKind::Waterfall {
        return None;
    }
    let (data, _) = chart::data(session, chart);
    let one = data.series.first()?;
    if one.values.len() > MOST_STEPS {
        return None;
    }
    let step = |at: usize| {
        let name = data.categories.get(at).map(|category| category.text.as_str());
        json!({ "name": name.unwrap_or_default(), "total": one.totals.contains(&at) })
    };
    Some((0..one.values.len()).map(step).collect())
}

/// Makes a bar of a waterfall a total, or a step again.
fn set_total(session: &Session, chart: &mut Chart, to: OneTotal) -> Result<(), Refused> {
    let gone = || Refused("This chart has changed. Try again.".into());
    let found = chart::drawn(session, chart).series.into_iter().next().ok_or_else(gone)?.0?;
    let (at, cells) = found;
    let data = chart::data(session, chart).0;
    let mut totals = data.series.into_iter().next().ok_or_else(gone)?.totals;
    if to.at >= cells.len() {
        return Err(gone());
    }
    totals.retain(|own| *own != to.at);
    if to.on {
        totals.push(to.at);
        totals.sort_unstable();
    }
    let address = |n: usize| session.address(&at.sheet, CellRange::cell(cells[n]));
    let series = chart.series.first_mut().ok_or_else(gone)?;
    // Those in rows that a filter leaves out stay as they are.
    let is_out = |text: &String| {
        chart::cells(session, text)
            .is_ok_and(|own| !own.range.cells().any(|pos| cells.contains(&pos)))
    };
    let mut new: Vec<String> = totals.into_iter().map(address).collect();
    new.extend(series.totals.iter().filter(|text| is_out(text)).cloned());
    series.totals = new;
    Ok(())
}

/// Whether a series of such a chart can have a scale of its own.
fn has_right(kind: ChartKind) -> bool {
    use ChartKind::{Area, Column, Combo, Line};
    matches!(kind, Combo | Line | Column | Area)
}

/// Whether the axis of the values shows percentages.
fn is_percent(session: &Session, chart: &Chart) -> bool {
    if matches!(chart.kind, ChartKind::ColumnStacked100 | ChartKind::BarStacked100) {
        return true;
    }
    let first = chart.series.first().and_then(|s| chart::cells(session, &s.values).ok());
    let line = first.and_then(|at| {
        let held = session.held(&at.sheet, CellRange::new(at.range.start, at.range.start));
        held.into_values().next().map(|line| line.into_owned())
    });
    let format = line.and_then(|line| line.format);
    format.is_some_and(|name| session.format(&name).is_some_and(NumberFormat::is_percent))
}

/// The cells that a chart draws, with its names: those on the sheet of its first series.
fn reads(session: &Session, chart: &Chart) -> Option<Value> {
    let series = chart.series.iter().flat_map(|s| {
        [Some(s.values.as_str()), s.x.as_deref(), s.name.as_ref().and_then(SeriesName::cell)]
    });
    let all = series.chain([chart.categories.as_deref()]).flatten();
    let all: Vec<Target> = all.filter_map(|text| chart::cells(session, text).ok()).collect();
    let first = all.first()?;
    let same: Vec<CellRange> =
        all.iter().filter(|at| at.sheet == first.sheet).map(|at| at.range).collect();
    let whole = same.iter().copied().reduce(sketch::join)?;
    let mut reads = json!({ "sheet": first.sheet, "range": Rect::of(whole) });
    let parts = apart(&same);
    if (2..=MOST_PARTS).contains(&parts.len()) {
        reads["parts"] = parts.into_iter().map(|part| json!(Rect::of(part))).collect();
    }
    Some(reads)
}

/// Beyond this many blocks, a chart is said to draw all between them.
const MOST_PARTS: usize = 8;

/// The blocks that ranges make, without the rows and the columns that none of them has.
fn apart(all: &[CellRange]) -> Vec<CellRange> {
    let runs = |of: fn(&CellRange) -> (u32, u32)| {
        let mut sides: Vec<(u32, u32)> = all.iter().map(of).collect();
        sides.sort_unstable();
        let mut runs: Vec<(u32, u32)> = Vec::new();
        for (from, to) in sides {
            match runs.last_mut() {
                Some(last) if from <= last.1 + 1 => last.1 = last.1.max(to),
                _ => runs.push((from, to)),
            }
        }
        runs
    };
    let (rows, cols) =
        (runs(|at| (at.start.row, at.end.row)), runs(|at| (at.start.col, at.end.col)));
    if rows.len() * cols.len() > MOST_PARTS {
        return Vec::new();
    }
    let block = |(top, bottom), (left, right)| {
        CellRange::new(CellPos::new(top, left), CellPos::new(bottom, right))
    };
    rows.iter().flat_map(|rows| cols.iter().map(move |cols| block(*rows, *cols))).collect()
}

/// The fields of the chart's file that change, where null takes one away.
pub(crate) fn change(
    session: &Session,
    sheet: &str,
    was: &Value,
    to: Rechart,
) -> Result<Json<String, Value>, Refused> {
    let mut chart: Chart = serde_json::from_value(was.clone())
        .map_err(|e| Refused(format!("This chart cannot be read: {e}.")))?;
    if let Some(range) = to.range {
        redraw(session, sheet, &mut chart, &parts_of(range, to.more), None)?;
    }
    if to.flip {
        flip(session, &mut chart)?;
    }
    if let Some(kind) = to.kind.filter(|kind| *kind != chart.kind) {
        turn(session, &mut chart, kind)?;
    }
    if let Some(title) = to.title {
        chart.title = Some(title.trim().to_string()).filter(|title| !title.is_empty());
    }
    let known = |color: &Option<Color>| match color {
        Some(Color::Token(name))
            if session.kit().color(Theme::Light, &Color::token(name)).is_none() =>
        {
            Err(Refused(format!("The brand kit has no color `{name}`.")))
        }
        _ => Ok(()),
    };
    if let Some(OneSlice { at, color }) = to.slice
        && let Some(series) = chart.series.first_mut()
    {
        known(&color)?;
        match color {
            Some(color) => _ = series.slices.insert(at + 1, color),
            None => _ = series.slices.remove(&(at + 1)),
        }
    }
    if let Some(place) = to.legend {
        chart.legend = match place {
            Place::Automatic => None,
            Place::None => Some(Legend::None),
            Place::Top => Some(Legend::Top),
            Place::Right => Some(Legend::Right),
            Place::Bottom => Some(Legend::Bottom),
        };
    }
    if let Some(axis) = to.axis {
        set_axis(&mut chart, axis)?;
    }
    if let Some(OneColor { series, color }) = to.color {
        known(&color)?;
        let series = chart.series.get_mut(series);
        let series = series.ok_or_else(|| Refused("This chart has changed. Try again.".into()))?;
        series.color = color;
        // A colour of its own takes the place of those for its sign.
        if chart.kind != ChartKind::Waterfall {
            series.good = None;
        }
    }
    if let Some(OneSeries { at, drawn_as, right }) = to.series {
        let series = chart.series.get_mut(at);
        let series = series.ok_or_else(|| Refused("This chart has changed. Try again.".into()))?;
        if let Some(drawn_as) = drawn_as {
            series.drawn_as = Some(drawn_as);
        }
        if let Some(right) = right {
            series.axis = right.then_some(AxisSide::Secondary);
        }
    }
    if let Some(total) = to.total {
        set_total(session, &mut chart, total)?;
    }
    if let (Some(good), Some(series)) = (to.good, chart.series.first_mut()) {
        series.good = match good {
            // What a waterfall does anyway is not written.
            OneWay::Up if chart.kind == ChartKind::Waterfall => None,
            OneWay::Up => Some(Way::Up),
            OneWay::Down => Some(Way::Down),
            OneWay::None => None,
        };
    }
    if let Some(labels) = to.labels {
        chart.series.iter_mut().for_each(|series| series.labels = labels);
    }
    let now = serde_json::to_value(&chart)
        .map_err(|e| Refused(format!("The chart cannot be saved: {e}.")))?;
    let field = |key: &str| {
        let (old, new) = (was.get(key), now.get(key));
        (old != new).then(|| (key.to_string(), new.cloned().unwrap_or_default()))
    };
    Ok(["type", "title", "categories", "series", "axes", "legend"]
        .into_iter()
        .filter_map(field)
        .collect())
}

/// Draws other cells. Series keep their colors by their place, and the chart its own title.
fn redraw(
    session: &Session,
    sheet: &str,
    chart: &mut Chart,
    parts: &[CellRange],
    turned: Option<bool>,
) -> Result<(), Refused> {
    let (_, file) = sketch::along(session, sheet, parts, chart.kind, &Default::default(), turned)?;
    let new: Chart = serde_json::from_value(file)
        .map_err(|e| Refused(format!("The chart does not read: {e}.")))?;
    // A title that was only the name of what it drew gives way to the next one.
    let given = match &chart.series[..] {
        [one] => one.name.as_ref().and_then(|name| chart::words(session, name).ok()),
        _ => None,
    };
    if chart.title == given {
        chart.title = new.title;
    }
    let mut series = new.series;
    let is_same = series.len() == chart.series.len();
    for (new, old) in series.iter_mut().zip(&chart.series) {
        // Turned around, they are other series.
        if turned.is_none() {
            new.color = old.color.clone();
            new.slices = old.slices.clone();
            if is_same {
                (new.drawn_as, new.axis) = (old.drawn_as, old.axis);
            }
        }
        new.labels = old.labels;
        if is_same || chart.kind == ChartKind::Waterfall {
            new.good = old.good;
        }
    }
    if chart.kind == ChartKind::Waterfall
        && turned.is_none()
        && let (Some(new), Some(old)) = (series.first_mut(), chart.series.first())
    {
        keep_totals(session, new, old);
    }
    chart.series = series;
    chart.categories = new.categories;
    Ok(())
}

/// Which cells are totals stays as it was for those that were drawn before. The others are guessed.
fn keep_totals(session: &Session, new: &mut Series, old: &Series) {
    let place = |text: &str| chart::cells(session, text).ok();
    let (Some(now), Some(was)) = (place(&new.values), place(&old.values)) else { return };
    let first = |text: &String| place(text).map(|at| (at.sheet, at.range.start));
    let is_in = |text: &String, all: &Target| {
        first(text).is_some_and(|(sheet, cell)| sheet == all.sheet && all.range.contains(cell))
    };
    let kept = old.totals.iter().filter(|text| is_in(text, &now));
    let guessed = new.totals.iter().filter(|text| !is_in(text, &was));
    let mut totals: Vec<String> = kept.chain(guessed).cloned().collect();
    totals.sort_by_key(|text| first(text).map(|(_, cell)| (cell.row, cell.col)));
    new.totals = totals;
}

/// Makes the series of the rows where they were of the columns, and the other way around.
fn flip(session: &Session, chart: &mut Chart) -> Result<(), Refused> {
    let gone = || Refused("The cells that this chart draws are gone.".into());
    let first = chart.series.first().ok_or_else(gone)?;
    let values = chart::cells(session, &first.values)?.range;
    let sides = [first.name.as_ref().and_then(SeriesName::cell), chart.categories.as_deref()];
    // A single number is read along where its name and the others' do not say so.
    let turned = match values.cols().cmp(&values.rows()) {
        Ordering::Greater => true,
        Ordering::Less => false,
        Ordering::Equal => sides.into_iter().flatten().any(|side| {
            chart::cells(session, side).is_ok_and(|at| at.range.start.row == values.start.row)
                && Some(side) != chart.categories.as_deref()
        }),
    };
    let all = reads(session, chart).ok_or_else(gone)?;
    let sheet = all["sheet"].as_str().unwrap_or_default().to_string();
    let range: Rect = serde_json::from_value(all["range"].clone()).map_err(|_| gone())?;
    let more: Vec<Rect> = serde_json::from_value(all["parts"].clone()).unwrap_or_default();
    let parts = if more.is_empty() { vec![range] } else { more };
    let parts: Vec<CellRange> = parts.into_iter().map(Rect::range).collect();
    let (series, labels) = (chart.series.len(), chart.series.iter().all(|s| s.labels));
    let apart = || {
        Refused(
            "The cells of this chart do not lie side by side, so its rows and columns cannot be \
             switched. Choose its cells first."
                .into(),
        )
    };
    let drawn = redraw(session, &sheet, chart, &parts, Some(!turned));
    drawn.map_err(|why| if parts.len() > 1 { apart() } else { why })?;
    // The cells between them would come along, and stay when it is turned back.
    let along = chart.series.first().and_then(|one| chart::values(session, &one.values).ok());
    if along.is_none_or(|(values, _)| values.len() != series) {
        return Err(apart());
    }
    chart.series.iter_mut().for_each(|series| series.labels = labels);
    Ok(())
}

fn set_axis(chart: &mut Chart, to: OneAxis) -> Result<(), Refused> {
    let axes = chart.axes.get_or_insert_with(|| Axes {
        category: None,
        value: None,
        secondary: None,
        other: Default::default(),
    });
    let place = match to.which {
        Which::Category => &mut axes.category,
        Which::Value => &mut axes.value,
        Which::Right => &mut axes.secondary,
    };
    let blank = Axis {
        title: None,
        format: None,
        min: None,
        max: None,
        hidden: false,
        other: Default::default(),
    };
    let axis = place.get_or_insert_with(|| blank.clone());
    if let Some(title) = to.title {
        axis.title = Some(title.trim().to_string()).filter(|title| !title.is_empty());
    }
    axis.min = to.min.unwrap_or(axis.min);
    axis.max = to.max.unwrap_or(axis.max);
    if axis.min.zip(axis.max).is_some_and(|(min, max)| min >= max) {
        return Err(Refused("The axis has to end above where it starts.".into()));
    }
    if *axis == blank {
        *place = None;
    }
    if axes.category.is_none()
        && axes.value.is_none()
        && axes.secondary.is_none()
        && axes.other.is_empty()
    {
        chart.axes = None;
    }
    Ok(())
}

/// The name of a series from the cell before its first one, when words are there.
fn head(session: &Session, values: &str) -> Option<SeriesName> {
    let at = chart::cells(session, values).ok()?;
    let CellRange { start, .. } = at.range;
    let before = match at.range.cols() > 1 {
        true => CellPos::new(start.row, start.col.checked_sub(1).filter(|col| *col > 0)?),
        false => CellPos::new(start.row.checked_sub(1).filter(|row| *row > 0)?, start.col),
    };
    let is_words = matches!(session.value(&at.sheet, before), CellValue::Text(_));
    let range = session.address(&at.sheet, CellRange::cell(before));
    is_words.then(|| serde_json::from_value(json!({ "ref": range })).ok()).flatten()
}

/// How many cells of a series are looked at for how large they are.
const MOST_COMPARED: usize = 1000;

/// Draws the same cells another way. Every range stays in the chart, so that it can be turned back: names
/// that are words stay as the names of the dots, and a series that became the direction across comes back
/// with the color that the kit gives it.
fn turn(session: &Session, chart: &mut Chart, kind: ChartKind) -> Result<(), Refused> {
    if kind == ChartKind::Scatter {
        let is_scale = |text: &String| {
            chart::values(session, text).is_ok_and(|(values, _)| {
                values.iter().any(|v| matches!(v, CellValue::Number(_)))
                    && values.iter().all(|v| matches!(v, CellValue::Number(_) | CellValue::Blank))
            })
        };
        let x = match chart.categories.take_if(|text| is_scale(text)) {
            Some(x) => x,
            None if chart.series.len() > 1 => chart.series.remove(0).values,
            None => {
                return Err(Refused(
                    "A scatter chart needs two columns of numbers, one for each direction.".into(),
                ));
            }
        };
        chart.series.iter_mut().for_each(|series| series.x = Some(x.clone()));
    } else if chart.kind == ChartKind::Scatter {
        let x = chart.series.first().and_then(|series| series.x.clone());
        chart.series.iter_mut().for_each(|series| series.x = None);
        match x {
            Some(values) if chart.categories.is_some() => {
                let first = json!({ "name": head(session, &values), "values": values });
                let first = serde_json::from_value(first)
                    .map_err(|e| Refused(format!("The chart does not read: {e}.")))?;
                chart.series.insert(0, first);
            }
            x => chart.categories = x,
        }
    }
    // The steps of a waterfall and the values of a column go up and down from different places.
    if (kind == ChartKind::Waterfall) != (chart.kind == ChartKind::Waterfall) {
        chart.series.iter_mut().for_each(|series| series.good = None);
    }
    let was_combo = chart.kind == ChartKind::Combo;
    for series in &mut chart.series {
        series.drawn_as = None;
        if was_combo {
            series.axis = None;
        }
    }
    if kind == ChartKind::Combo
        && let [_, .., last] = &mut chart.series[..]
    {
        last.drawn_as = Some(SeriesKind::Line);
        // On one scale, a margin beside amounts would lie flat on the bottom.
        let sort = |series: &Series| {
            let at = chart::cells(session, &series.values).ok()?;
            Some(sketch::sort_of(session, &at.sheet, at.range.cells().take(MOST_COMPARED)))
        };
        let [others @ .., last] = &mut chart.series[..] else { return Ok(()) };
        let own = sort(last);
        if others.iter().all(|other| {
            own.zip(sort(other)).is_some_and(|(own, other)| sketch::is_apart(own, other))
        }) {
            last.axis = Some(AxisSide::Secondary);
        }
    }
    if kind == ChartKind::Waterfall
        && let Some(one) = chart.series.first_mut().filter(|one| one.totals.is_empty())
    {
        one.totals = chart::find_totals(session, &one.values)?;
    }
    chart.kind = kind;
    Ok(())
}
