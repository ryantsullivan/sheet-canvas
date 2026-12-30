//! Draws a workbook's charts as SVG.
//!
//! [`draw`] takes a chart as `charts/<id>.json` holds it, the values its ranges have now, and the
//! brand kit's chart style. It gives the picture and, for the page, the places a pointer or a key can
//! rest on, each with the values to show there. The engine turns the same picture into a PNG, so
//! Claude looks at what the person sees.
//!
//! A value that is an error or text is never drawn as a number. It leaves a gap; where it would
//! make a whole wrong, such as a stack or a pie, that whole is left out. [`Drawing::notes`] says so.

mod axes;
mod pie;
mod plot;
mod scale;
mod scatter;
mod spark;
mod svg;
mod taken;
pub mod text;
pub mod waterfall;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use sheet_kit::{Legend, SheetKit, Theme};
use sheet_model::files::{Axes, Axis, Chart, ChartKind, Legend as LegendPlace, SeriesKind, Way};
use sheet_model::numfmt::NumberFormat;
use sheet_model::style::Rgb;
use sheet_model::{BUILTIN_FORMATS, CellValue, Color, ErrorCode};

pub use plot::ink;
pub use spark::spark;
use svg::{Svg, hex};
use taken::Taken;

/// Points read from each series. A chart of more says nothing a chart of these does not.
const MOST_POINTS: usize = 10_000;
/// Greater numbers are not drawn: sums and steps of them could pass what a number can hold.
const LARGEST: f64 = 1e300;
/// The smallest picture that still holds a plot.
const LEAST: (f64, f64) = (80.0, 60.0);

/// The values behind a chart, read from its ranges.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ChartData {
    /// One for each point along the category axis. Points without one are numbered.
    pub categories: Vec<Category>,
    /// In the order of the chart's own series.
    pub series: Vec<SeriesData>,
    /// The workbook's number formats by name, as Excel codes, for the axes.
    pub formats: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Category {
    /// As the cell shows it.
    pub text: String,
    /// The number in the cell, for an axis with a format of its own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub number: Option<f64>,
    /// Whether that number is a date, so a line can keep dates their true distance apart.
    pub date: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SeriesData {
    pub name: String,
    pub values: Vec<CellValue>,
    /// Scatter charts only.
    pub x: Vec<CellValue>,
    /// The Excel codes of the cells' number formats.
    pub format: Option<String>,
    pub x_format: Option<String>,
    /// Waterfall charts only: which values are totals, by their place from 0, in order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub totals: Vec<usize>,
}

/// How charts look: a kit's chart style in one theme, with sizes in CSS pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub font: String,
    pub palette: Vec<Rgb>,
    pub highlight: Rgb,
    pub muted: Rgb,
    pub text: Rgb,
    pub title: (Rgb, f64, bool),
    pub axis: Rgb,
    pub gridlines: Option<Rgb>,
    /// What the chart lies on, which also separates marks that touch.
    pub surface: Rgb,
    pub size: f64,
    pub line_width: f64,
    /// The gap between groups of columns, as a share of a column's width.
    pub gap: f64,
    pub legend: Legend,
    /// The kit's colours a series can name.
    pub tokens: BTreeMap<String, Rgb>,
}

impl Look {
    pub fn new(kit: &SheetKit, theme: Theme) -> Self {
        const PIXELS: f64 = 96.0 / 72.0;
        let named = |name: &str, or: Rgb| kit.color(theme, &Color::token(name)).unwrap_or(or);
        let ink =
            named("text", if theme == Theme::Dark { Rgb(236, 235, 231) } else { Rgb(31, 30, 28) });
        let color = |color: &Color| kit.color(theme, color).unwrap_or(ink);
        let style = &kit.charts;
        let palette: Vec<Rgb> = style.palette.iter().map(color).collect();
        Self {
            font: kit.font.family.clone(),
            palette: if palette.is_empty() { vec![ink] } else { palette },
            highlight: color(&style.highlight),
            muted: color(&style.muted),
            text: color(&style.text),
            title: (color(&style.title.color), style.title.size * PIXELS, style.title.bold),
            axis: color(&style.axis),
            gridlines: style.gridlines.as_ref().map(color),
            surface: named(
                "surface",
                if theme == Theme::Dark { Rgb(30, 30, 28) } else { Rgb(255, 255, 255) },
            ),
            size: style.size * PIXELS,
            line_width: style.line_width * PIXELS,
            gap: f64::from(style.gap) / 100.0,
            legend: style.legend,
            tokens: kit.colors(theme).clone(),
        }
    }

    /// The kit's colour for what is good, or for what is not.
    fn verdict(&self, is_good: bool) -> Rgb {
        let (name, other) = if is_good { ("success", 1) } else { ("danger", 2) };
        let token = self.tokens.get(name).copied();
        token.unwrap_or_else(|| self.palette[other % self.palette.len()])
    }

    /// The colour of the entry at `at`. Past the end of the palette the colours come again, lighter
    /// and darker in turn, and never so close to the surface that they are lost.
    fn color(&self, at: usize) -> Rgb {
        let color = self.palette[at % self.palette.len()];
        match at / self.palette.len() % 4 {
            0 => color,
            1 => mix(color, self.surface, 0.4),
            2 => mix(color, self.title.0, 0.45),
            _ => mix(color, self.surface, 0.6),
        }
    }
}

fn is_pie(spec: &Chart) -> bool {
    matches!(spec.kind, ChartKind::Pie | ChartKind::Doughnut)
}

/// The colours of a series' columns from zero up and below zero, when it says which way is good.
pub fn sign_colors(spec: &Chart, look: &Look, series: usize) -> Option<(Rgb, Rgb)> {
    let one = spec.series.get(series)?;
    let is_column = match spec.kind {
        ChartKind::Column | ChartKind::Bar => true,
        ChartKind::Combo => matches!(one.drawn_as, None | Some(SeriesKind::Column)),
        _ => false,
    };
    let (good, bad) = (look.verdict(true), look.verdict(false));
    match one.good.filter(|_| is_column)? {
        Way::Up => Some((good, bad)),
        Way::Down => Some((bad, good)),
    }
}

/// The colour of a whole series, or of a slice.
pub fn entry_color(spec: &Chart, look: &Look, entry: usize) -> Rgb {
    if let Some((above, _)) = sign_colors(spec, look, entry) {
        return above;
    }
    let chosen = match is_pie(spec) {
        true => spec.series.first().and_then(|s| s.slices.get(&(entry as u32 + 1)).cloned()),
        false => spec.series.get(entry).and_then(|s| s.color.clone()),
    };
    match chosen {
        Some(Color::Fixed(rgb)) => rgb,
        Some(Color::Token(name)) => {
            look.tokens.get(&name).copied().unwrap_or_else(|| look.color(entry))
        }
        None => look.color(entry),
    }
}

/// The colour of one point, which stands out or steps back when its series highlights some. `value` is
/// what it shows, if that is a number.
pub fn point_color(spec: &Chart, look: &Look, series: usize, at: usize, value: Option<f64>) -> Rgb {
    if let Some((above, below)) = sign_colors(spec, look, series) {
        let own = if value.is_some_and(|n| n < 0.0) { below } else { above };
        let lit = &spec.series[series].highlight;
        let is_lit = lit.is_empty() || lit.contains(&(at as u32 + 1));
        return if is_lit { own } else { mix(own, look.surface, 0.6) };
    }
    match spec.series.get(series).map(|s| &s.highlight[..]) {
        Some([]) | None => entry_color(spec, look, if is_pie(spec) { at } else { series }),
        // Beside other series, a point keeps the colour that the legend gives its own.
        Some(points) if !is_pie(spec) && spec.series.len() > 1 => {
            let own = entry_color(spec, look, series);
            let lit = points.contains(&(at as u32 + 1));
            if lit { own } else { mix(own, look.surface, 0.6) }
        }
        Some(points) if points.contains(&(at as u32 + 1)) => look.highlight,
        Some(_) => look.muted,
    }
}

/// `share` of the way from one colour to another.
pub(crate) fn mix(from: Rgb, to: Rgb, share: f64) -> Rgb {
    let part = |a: u8, b: u8| (f64::from(a) + (f64::from(b) - f64::from(a)) * share).round() as u8;
    Rgb(part(from.0, to.0), part(from.1, to.1), part(from.2, to.2))
}

/// The space around a whole picture.
pub const EDGE: f64 = 12.0;

/// What is asked of [`draw`].
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Frame {
    pub width: f64,
    pub height: f64,
    /// Draws the title, the legend and the source line too. The page writes those itself, as text.
    #[serde(default)]
    pub whole: bool,
}

/// A chart, drawn.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Drawing {
    pub svg: String,
    pub width: f64,
    pub height: f64,
    /// What a screen reader says for the picture as a whole.
    pub alt: String,
    /// The words that the page writes itself.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// The series, or the slices of a pie, with their colours.
    pub entries: Vec<Entry>,
    /// Where the legend belongs. `none` as well when there is only one series.
    pub legend: LegendPlace,
    /// In reading order.
    pub spots: Vec<Spot>,
    /// Whether a pointer finds the nearest spot anywhere in the plot, or has to be over one.
    pub nearest: bool,
    /// How many categories are drawn and have no spot, because there are so many.
    pub skipped: usize,
    /// What is not drawn, and why, as sentences.
    pub notes: Vec<String>,
    /// Whether the picture was too small for anything but its marks, which then fill all of it.
    #[serde(skip)]
    pub bare: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Entry {
    pub name: String,
    pub color: String,
    pub mark: Mark,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Mark {
    Box,
    Line,
    Dot,
}

/// A place to rest on: a category, a point of a scatter chart, or a slice.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Spot {
    /// The area that belongs to it.
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub label: String,
    /// Which category or point it is, counted from 0, so the page can find its cells.
    pub index: usize,
    pub values: Vec<SpotValue>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SpotValue {
    /// Which of [`Drawing::entries`] it belongs to.
    pub entry: usize,
    /// As its cell shows it, errors included.
    pub text: String,
    /// The part of the whole, in a pie or a 100% stack.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub share: Option<String>,
    /// The end of its mark, or nothing when it is not drawn.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<(f64, f64)>,
    /// The colour of its mark, when that is not its entry's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

/// Everything the parts that draw have in common.
struct Canvas<'a> {
    spec: &'a Chart,
    data: &'a ChartData,
    look: &'a Look,
    /// The whole picture's width and height.
    frame: (f64, f64),
    /// The category axis' own number format.
    dates_as: Option<NumberFormat>,
    svg: Svg,
    out: Drawing,
    /// What the labels of values keep clear of.
    taken: Taken,
}

/// A rectangle, by its edges.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Area {
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
}

impl Area {
    /// Whether a plot this size can still be read.
    fn is_enough(&self) -> bool {
        self.width() >= 24.0 && self.height() >= 18.0
    }
    fn width(&self) -> f64 {
        self.right - self.left
    }
    fn height(&self) -> f64 {
        self.bottom - self.top
    }
}

/// Draws a chart.
pub fn draw(spec: &Chart, data: &ChartData, look: &Look, frame: Frame) -> Drawing {
    let side = |given: f64, least: f64| {
        if given.is_finite() { given.clamp(least, 10_000.0) } else { least }
    };
    let (width, height) = (side(frame.width, LEAST.0), side(frame.height, LEAST.1));
    let blank = Drawing {
        svg: String::new(),
        width,
        height,
        title: spec.title.clone(),
        subtitle: spec.subtitle.clone(),
        source: spec.source.clone(),
        alt: String::new(),
        entries: Vec::new(),
        legend: LegendPlace::None,
        spots: Vec::new(),
        skipped: 0,
        nearest: false,
        notes: Vec::new(),
        bare: false,
    };
    let picture = Area { left: 0.0, top: 0.0, right: width, bottom: height };
    let one;
    let spec = match spec.kind {
        ChartKind::Waterfall if spec.series.len() > 1 => {
            one = Chart { series: spec.series[..1].to_vec(), ..spec.clone() };
            &one
        }
        _ => spec,
    };
    // In a picture too small for its labels, the marks matter more.
    let bare = without_labels(spec);
    let attempt = |spec: &Chart, whole: bool| {
        let (svg, out) = (Svg::default(), blank.clone());
        let mut canvas = Canvas {
            spec,
            data,
            look,
            frame: (width, height),
            dates_as: None,
            svg,
            out,
            taken: Taken::default(),
        };
        let axis = spec.axes.as_ref().and_then(|a| a.category.as_ref());
        canvas.dates_as = canvas.axis_format(axis.and_then(|a| a.format.as_ref()), None);
        canvas.out.entries = canvas.entries();
        canvas.out.legend = canvas.legend_place();
        let area = if whole { canvas.surround(picture) } else { picture };
        let fits = if canvas.count() == 0 {
            canvas.nothing(area, "There are no values to draw yet.");
            true
        } else {
            match spec.kind {
                ChartKind::Pie | ChartKind::Doughnut => {
                    canvas.pie(area);
                    area.is_enough()
                }
                ChartKind::Scatter => canvas.scatter(area),
                _ => canvas.plot(area),
            }
        };
        (canvas.finish(), fits)
    };
    match attempt(spec, frame.whole) {
        (drawing, true) => drawing,
        _ => Drawing { bare: true, ..attempt(&bare, false).0 },
    }
}

/// The same chart with nothing around its marks.
fn without_labels(spec: &Chart) -> Chart {
    // The ends still count, and so does the format, which names a category under the pointer too.
    let bare = |axis: Option<&Axis>| {
        let (min, max) = axis.map_or((None, None), |a| (a.min, a.max));
        let format = axis.and_then(|a| a.format.clone());
        Some(Axis { title: None, format, min, max, hidden: true, other: Default::default() })
    };
    let axes = spec.axes.as_ref();
    let axes = Axes {
        category: bare(axes.and_then(|a| a.category.as_ref())),
        value: bare(axes.and_then(|a| a.value.as_ref())),
        secondary: bare(axes.and_then(|a| a.secondary.as_ref())),
        other: Default::default(),
    };
    Chart { axes: Some(axes), ..spec.clone() }
}

impl Canvas<'_> {
    fn is_pie(&self) -> bool {
        is_pie(self.spec)
    }

    fn is_waterfall(&self) -> bool {
        self.spec.kind == ChartKind::Waterfall
    }

    /// What a point of a waterfall is.
    fn step(&self, at: usize) -> waterfall::Step {
        let is_total = self.data.series.first().is_some_and(|s| s.totals.contains(&at));
        waterfall::Step::of(is_total, self.number(0, at).unwrap_or(0.0))
    }

    /// How many points the longest series has.
    fn count(&self) -> usize {
        let series = self.spec.series.len().min(if self.is_pie() { 1 } else { usize::MAX });
        let lengths = self.data.series.iter().take(series).map(|s| {
            // Blank cells at the end of a range are room to grow into.
            s.values.iter().rposition(|v| *v != CellValue::Blank).map_or(0, |last| last + 1)
        });
        lengths.max().unwrap_or(0).min(MOST_POINTS)
    }

    fn value(&self, series: usize, at: usize) -> &CellValue {
        self.data.series.get(series).and_then(|s| s.values.get(at)).unwrap_or(&CellValue::Blank)
    }

    /// A value that can be drawn.
    fn number(&self, series: usize, at: usize) -> Option<f64> {
        number(self.value(series, at))
    }

    fn category(&self, at: usize) -> String {
        let category = self.data.categories.get(at);
        if let (Some(format), Some(n)) = (&self.dates_as, category.and_then(|c| c.number)) {
            return format.show(&CellValue::Number(n)).text;
        }
        match category {
            Some(category) if !category.text.is_empty() => category.text.clone(),
            _ => (at + 1).to_string(),
        }
    }

    fn series_name(&self, at: usize) -> String {
        match self.data.series.get(at) {
            Some(series) if !series.name.is_empty() => series.name.clone(),
            _ => format!("Series {}", at + 1),
        }
    }

    /// The number format of a series' cells.
    fn format(&self, series: usize) -> Option<NumberFormat> {
        parse(self.data.series.get(series)?.format.as_deref()?)
    }

    /// The format an axis names, or else that of the cells.
    fn axis_format(&self, name: Option<&String>, cells: Option<&str>) -> Option<NumberFormat> {
        let named = name.and_then(|name| {
            let own = self.data.formats.get(name).map(String::as_str);
            own.or_else(|| BUILTIN_FORMATS.iter().find(|(n, _)| n == name).map(|(_, code)| *code))
        });
        parse(named.or(cells)?)
    }

    fn color(&self, entry: usize) -> Rgb {
        entry_color(self.spec, self.look, entry)
    }

    fn point_color(&self, series: usize, at: usize) -> Rgb {
        if self.is_waterfall() {
            return waterfall::color(self.spec, self.look, self.step(at), at);
        }
        point_color(self.spec, self.look, series, at, self.number(series, at))
    }

    fn entries(&self) -> Vec<Entry> {
        if self.is_pie() {
            let entry = |at| Entry {
                name: self.category(at),
                color: hex(self.point_color(0, at)),
                mark: Mark::Box,
            };
            return (0..self.count()).map(entry).collect();
        }
        if self.is_waterfall() {
            let entry = |step: waterfall::Step| Entry {
                name: step.name().to_string(),
                color: hex(waterfall::step_color(self.spec, self.look, step)),
                mark: Mark::Box,
            };
            return waterfall::Step::ALL.map(entry).to_vec();
        }
        let entry = |at| Entry {
            name: self.series_name(at),
            color: hex(self.color(at)),
            mark: match self.kind(at) {
                plot::Kind::Line => Mark::Line,
                _ if self.spec.kind == ChartKind::Scatter => Mark::Dot,
                _ => Mark::Box,
            },
        };
        (0..self.spec.series.len()).map(entry).collect()
    }

    fn legend_place(&self) -> LegendPlace {
        // One series is named by the title, and the steps of a waterfall by what they are called.
        match self.spec.legend {
            Some(place) => place,
            None if self.is_waterfall() => LegendPlace::None,
            None if self.out.entries.len() < 2 => LegendPlace::None,
            None => match self.look.legend {
                Legend::None => LegendPlace::None,
                Legend::Top => LegendPlace::Top,
                Legend::Right => LegendPlace::Right,
                Legend::Bottom => LegendPlace::Bottom,
            },
        }
    }

    /// Notes the cells of a series that hold something which is not a number.
    fn note_gaps(&mut self) {
        let series = if self.is_pie() { 1 } else { self.spec.series.len() };
        for at in 0..series.min(self.data.series.len()) {
            let values = &self.data.series[at].values;
            let is_gap = |v: &&CellValue| {
                matches!(v, CellValue::Error { error: ErrorCode::NotAvailable, .. })
            };
            let gaps = values.iter().filter(is_gap).count();
            let errors =
                values.iter().filter(|v| matches!(v, CellValue::Error { .. })).count() - gaps;
            let texts = values
                .iter()
                .filter(|v| !matches!(v, CellValue::Error { .. }) && unknown(v))
                .count();
            let name = self.series_name(at);
            let cells = |n| if n == 1 { "1 cell".to_string() } else { format!("{n} cells") };
            if errors > 0 {
                self.out
                    .notes
                    .push(format!("{name} has {} with an error, not drawn.", cells(errors)));
            }
            if gaps > 0 {
                // Often on purpose, as for a month that a filter leaves out.
                let points = if gaps == 1 { "1 point".into() } else { format!("{gaps} points") };
                self.out.notes.push(format!("{name} has no value for {points}."));
            }
            if texts > 0 {
                self.out.notes.push(format!(
                    "{name} has {} without a number to draw, not drawn.",
                    cells(texts)
                ));
            }
            if values.len() > MOST_POINTS
                && values[MOST_POINTS..].iter().any(|v| *v != CellValue::Blank)
            {
                self.out
                    .notes
                    .push(format!("{name} is drawn up to its first {MOST_POINTS} points."));
            }
        }
    }

    /// Says how many values lie past an end that the person set.
    fn note_past(&mut self, past: usize) {
        if past > 0 {
            let values =
                if past == 1 { "1 value lies".into() } else { format!("{past} values lie") };
            self.out.notes.push(format!("{values} past the ends set for an axis."));
        }
    }

    fn nothing(&mut self, area: Area, why: &str) {
        self.out.spots.clear();
        let (x, y) = ((area.left + area.right) / 2.0, (area.top + area.bottom) / 2.0);
        let lines = text::wrap(why, self.look.size, false, area.width() - 8.0, 3);
        let first = y - (lines.len() as f64 - 1.0) * self.look.size * 0.7;
        for (at, line) in lines.iter().enumerate() {
            let y = first + at as f64 * self.look.size * 1.4;
            self.svg.text(x, y, "middle", self.look.text, line);
        }
    }

    /// The title above, the source below and the legend on its side. Returns what is left.
    fn surround(&mut self, mut area: Area) -> Area {
        let (color, size, bold) = self.look.title;
        let small = self.look.size;
        area = Area { left: EDGE, top: EDGE, right: area.right - EDGE, bottom: area.bottom - EDGE };
        for line in
            text::wrap(self.spec.title.as_deref().unwrap_or(""), size, bold, area.width(), 2)
        {
            self.svg.styled(area.left, area.top + size, "start", color, &line, size, bold);
            area.top += size * 1.3;
        }
        for line in
            text::wrap(self.spec.subtitle.as_deref().unwrap_or(""), small, false, area.width(), 2)
        {
            self.svg.text(area.left, area.top + small, "start", self.look.text, &line);
            area.top += small * 1.4;
        }
        if area.top > EDGE {
            // Room for the highest label, which stands half above its line.
            area.top += small * 1.2;
        }
        if let Some(source) = &self.spec.source {
            let text = text::shorten(&format!("Source: {source}"), small, false, area.width());
            self.svg.text(area.left, area.bottom - small * 0.2, "start", self.look.text, &text);
            area.bottom -= small * 1.8;
        }
        self.legend(area)
    }

    fn legend(&mut self, mut area: Area) -> Area {
        let (size, line) = (self.look.size, self.look.size * 1.6);
        let key = size * 0.8;
        let entries = self.out.entries.clone();
        let room = match self.out.legend {
            LegendPlace::None => return area,
            LegendPlace::Right => area.width() * 0.35,
            _ => area.width(),
        } - key * 1.6;
        let names: Vec<String> =
            entries.iter().map(|e| text::shorten(&e.name, size, false, room)).collect();
        let widths: Vec<f64> =
            names.iter().map(|n| key * 1.6 + text::width(n, size, false)).collect();
        // Where each entry goes, from the legend's own corner.
        let mut places = Vec::new();
        let (mut x, mut y) = (0.0, 0.0);
        for width in &widths {
            if self.out.legend != LegendPlace::Right && x > 0.0 && x + width > area.width() {
                (x, y) = (0.0, y + line);
            }
            places.push((x, y));
            if self.out.legend == LegendPlace::Right { y += line } else { x += width + size * 1.4 }
        }
        let height = if self.out.legend == LegendPlace::Right { y } else { y + line };
        // Never more than half of the picture; the rest of the entries are left to the table.
        let most =
            if self.out.legend == LegendPlace::Right { area.height() } else { area.height() / 2.0 };
        let shown = height.min((most / line).floor() * line);
        let corner = match self.out.legend {
            LegendPlace::Right => {
                (area.right - widths.iter().fold(0.0, |a: f64, b| a.max(*b)), area.top)
            }
            LegendPlace::Top => (area.left, area.top),
            _ => (area.left, area.bottom - shown),
        };
        for ((entry, name), (x, y)) in entries.iter().zip(&names).zip(places) {
            if y + line > shown + 0.01 {
                continue;
            }
            let (x, middle) = (corner.0 + x, corner.1 + y + line / 2.0);
            match entry.mark {
                Mark::Box => self.svg.raw(&format!(
                    r#"<rect x="{}" y="{}" width="{}" height="{}" rx="2" fill="{}"/>"#,
                    svg::n(x),
                    svg::n(middle - key / 2.0),
                    svg::n(key),
                    svg::n(key),
                    entry.color
                )),
                Mark::Line => self.svg.raw(&format!(
                    r#"<path d="M{} {}h{}" stroke="{}" stroke-width="{}" stroke-linecap="round"/>"#,
                    svg::n(x),
                    svg::n(middle),
                    svg::n(key),
                    entry.color,
                    svg::n(self.look.line_width)
                )),
                Mark::Dot => self.svg.raw(&format!(
                    r#"<circle cx="{}" cy="{}" r="{}" fill="{}"/>"#,
                    svg::n(x + key / 2.0),
                    svg::n(middle),
                    svg::n(key / 2.0),
                    entry.color
                )),
            }
            self.svg.text(x + key * 1.6, middle + size * 0.35, "start", self.look.text, name);
        }
        match self.out.legend {
            LegendPlace::Right => area.right = corner.0 - size,
            LegendPlace::Top => area.top += shown + size * 0.4,
            _ => area.bottom -= shown + size * 0.4,
        }
        area
    }

    fn finish(mut self) -> Drawing {
        self.note_gaps();
        let (width, height) = self.frame;
        let title = self.spec.title.clone().unwrap_or_else(|| "Chart".to_string());
        self.out.alt = self.spec.alt.clone().unwrap_or(title);
        self.out.svg =
            self.svg.finish(width, height, &self.look.font, self.look.size, &self.out.alt);
        self.out
    }
}

/// A cell that holds something else than a number to draw, so any whole it is part of is not known.
/// A blank cell counts as nothing.
pub(crate) fn unknown(value: &CellValue) -> bool {
    *value != CellValue::Blank && number(value).is_none()
}

pub(crate) fn number(value: &CellValue) -> Option<f64> {
    match value {
        CellValue::Number(n) if n.abs() <= LARGEST => Some(*n),
        _ => None,
    }
}

/// A format that says something of its own; `General` is left to the reader of the value.
fn parse(code: &str) -> Option<NumberFormat> {
    if code.eq_ignore_ascii_case("general") { None } else { NumberFormat::parse(code).ok() }
}

/// A value as its cell shows it.
pub(crate) fn show(format: Option<&NumberFormat>, value: &CellValue) -> String {
    static GENERAL: std::sync::LazyLock<NumberFormat> =
        std::sync::LazyLock::new(|| NumberFormat::parse("General").expect("General is a format"));
    format.unwrap_or(&GENERAL).show(value).text
}

/// A part of a whole, as a percentage.
pub(crate) fn share(part: f64, whole: f64) -> String {
    let percent = part / whole * 100.0;
    match percent {
        p if p > 0.0 && p < 1.0 => "<1%".into(),
        p if p < 0.0 && p > -1.0 => ">-1%".into(),
        p => format!("{}%", p.round() + 0.0),
    }
}
