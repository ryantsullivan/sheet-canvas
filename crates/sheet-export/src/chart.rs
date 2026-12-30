//! Native charts. Their data stays in the cells, and [`crate::patch`] adds the copy that viewers draw.

use rust_xlsxwriter as xl;
use sheet_model::style::Rgb;
use sheet_model::{CellPos, MAX_COLS, MAX_ROWS};

use crate::book::{
    Axis, Book, Chart, ChartKind, ChartLook, ChartRange, Legend, Series, SeriesName, Sheet,
};
use crate::patch;
use crate::xlsx::{ExportError, at0};

/// Lies between the slices of a pie.
const PAPER: u32 = 0xFFFFFF;

pub fn check(book: &Book) -> Result<(), ExportError> {
    book.sheets
        .iter()
        .flat_map(|sheet| &sheet.charts)
        .try_for_each(|chart| check_one(chart, &book.sheets))
}

/// Refuses a chart that Excel would not draw.
pub fn check_one(chart: &Chart, sheets: &[Sheet]) -> Result<(), ExportError> {
    let mixed = match &chart.combo {
        Some((kind, _)) => !is_upright(chart.kind) || !is_upright(*kind),
        None => !is_upright(chart.kind) && chart.kind != ChartKind::Scatter && !on_one_axis(chart),
    };
    if mixed {
        return Err(ExportError::ChartMix { chart: chart.name.clone() });
    }
    for series in all_series(chart) {
        let name = match &series.name {
            SeriesName::Cell(range) => Some(range),
            SeriesName::Text(_) => None,
        };
        for read in series.categories.iter().chain(name).chain([&series.values]) {
            let chart = chart.name.clone();
            if !sheets.iter().any(|sheet| sheet.name == read.sheet) {
                return Err(ExportError::ChartSheet { chart, sheet: read.sheet.clone() });
            }
            if read.range.rows() > 1 && read.range.cols() > 1 {
                return Err(ExportError::ChartRange { chart });
            }
        }
    }
    Ok(())
}

fn is_bar(kind: ChartKind) -> bool {
    matches!(kind, ChartKind::Bar | ChartKind::BarStacked | ChartKind::BarPercent)
}

/// Charts on a horizontal category axis, which can share it.
fn is_upright(kind: ChartKind) -> bool {
    !is_bar(kind) && !matches!(kind, ChartKind::Scatter | ChartKind::Pie | ChartKind::Doughnut)
}

fn all_series(chart: &Chart) -> impl Iterator<Item = &Series> {
    chart.series.iter().chain(chart.combo.iter().flat_map(|(_, series)| series))
}

fn on_one_axis(chart: &Chart) -> bool {
    let mut axes = all_series(chart).map(|series| series.second_axis);
    let first = axes.next();
    axes.all(|axis| Some(axis) == first)
}

pub fn draw(chart: &Chart, look: &ChartLook) -> xl::Chart {
    // A second axis with nothing on the first would leave an empty scale, so it becomes the first.
    let one_axis = on_one_axis(chart);
    let value_axis = match chart.series.first() {
        Some(series) if one_axis && series.second_axis => &chart.second_axis,
        _ => &chart.value_axis,
    };
    let mut plots = vec![(chart.kind, &chart.series)];
    if let Some((kind, series)) = &chart.combo {
        // The series on the first axis have to come first.
        let after = one_axis || !chart.series.iter().all(|series| series.second_axis);
        plots.insert(usize::from(after), (*kind, series));
    }
    let mut out = plot(plots[0].0, plots[0].1, !one_axis, look);
    if let Some((kind, series)) = plots.get(1) {
        out.combine(&plot(*kind, series, !one_axis, look));
    }
    // A chart keeps its data when the cells it reads are hidden by hand.
    if !chart.only_visible {
        out.show_hidden_data();
    }
    out.set_name(&chart.name);
    if let Some(alt) = &chart.alt {
        out.set_alt_text(shortened(alt));
    }
    let source = chart.source.as_ref().map(|source| format!("Source: {source}"));
    let title =
        patch::titles(chart.title.as_deref(), &[chart.subtitle.as_deref(), source.as_deref()]);
    match title {
        Some(title) => out.title().set_name(&title).set_font(&title_font(look)),
        None => out.title().set_hidden(),
    };
    out.set_width(chart.size.0).set_height(chart.size.1);
    match chart.legend {
        Legend::None => out.legend().set_hidden(),
        Legend::Top => out.legend().set_position(xl::ChartLegendPosition::Top),
        Legend::Right => out.legend().set_position(xl::ChartLegendPosition::Right),
        Legend::Bottom => out.legend().set_position(xl::ChartLegendPosition::Bottom),
    };
    out.legend().set_font(&font(look));
    let bars = is_bar(chart.kind);
    if bars {
        // A bar chart lies on its side: its categories run down the vertical axis. Excel starts
        // them at the bottom, and people expect the sheet's own order.
        label(out.y_axis(), &chart.category_axis, look)
            .set_reverse()
            .set_crossing(xl::ChartAxisCrossing::Max)
            .set_major_gridlines(false);
        grid(label(out.x_axis(), value_axis, look), look);
    } else {
        label(out.x_axis(), &chart.category_axis, look);
        grid(label(out.y_axis(), value_axis, look), look);
        if !one_axis {
            label(out.y2_axis(), &chart.second_axis, look);
        }
    }
    // Category labels stay at the edge of the plot when values go below zero.
    let categories = if bars { out.y_axis() } else { out.x_axis() };
    categories.set_label_position(xl::ChartAxisLabelPosition::Low);
    match chart.category_axis.by_date {
        Some(true) => _ = categories.set_date_axis(true),
        Some(false) => _ = categories.set_text_axis(true),
        None => {}
    }
    if let Some(color) = look.axis {
        categories
            .set_format(xl::ChartFormat::new().set_line(xl::ChartLine::new().set_color(color)));
    }
    // An area starts at the edge of the plot, where a column beside it would lose its outer half.
    let is_column = |kind: ChartKind| {
        matches!(kind, ChartKind::Column | ChartKind::ColumnStacked | ChartKind::ColumnPercent)
    };
    if chart.combo.is_some() && plots.iter().any(|(kind, _)| is_column(*kind)) {
        out.x_axis().set_position_between_ticks(true);
        out.x2_axis().set_position_between_ticks(true);
    }
    // The second value axis has categories of its own, which nobody sees.
    if !bars && !one_axis {
        match chart.category_axis.by_date {
            Some(true) => _ = out.x2_axis().set_date_axis(true),
            Some(false) => _ = out.x2_axis().set_text_axis(true),
            None => {}
        }
    }
    out
}

/// A description no longer than the 255 characters Excel keeps.
fn shortened(text: &str) -> String {
    if text.encode_utf16().count() <= 255 {
        return text.into();
    }
    let mut room: usize = 254;
    let kept = text.chars().take_while(|c| {
        let left = room.checked_sub(c.len_utf16());
        room = left.unwrap_or(0);
        left.is_some()
    });
    kept.chain(['…']).collect()
}

fn label<'a>(out: &'a mut xl::ChartAxis, axis: &Axis, look: &ChartLook) -> &'a mut xl::ChartAxis {
    out.set_font(&font(look)).set_name_font(font(look).unset_bold()).set_hidden(axis.hidden);
    if let Some(min) = axis.min {
        out.set_min(min);
    }
    if let Some(max) = axis.max {
        out.set_max(max);
    }
    // Excel would show the title of an axis that is hidden.
    if let Some(title) = axis.title.as_ref().filter(|_| !axis.hidden) {
        out.set_name(&patch::title(title));
    }
    if let Some(format) = &axis.format {
        out.set_num_format(format);
    }
    out
}

fn grid(axis: &mut xl::ChartAxis, look: &ChartLook) {
    axis.set_major_gridlines(look.gridlines.is_some());
    if let Some(color) = look.gridlines {
        axis.set_major_gridlines_line(xl::ChartLine::new().set_color(color));
    }
}

fn font(look: &ChartLook) -> xl::ChartFont {
    let mut font = xl::ChartFont::new();
    font.set_size(look.size);
    if let Some(name) = &look.font {
        font.set_name(name);
    }
    if let Some(color) = look.text {
        font.set_color(color);
    }
    font
}

fn title_font(look: &ChartLook) -> xl::ChartFont {
    let mut font = font(look);
    font.set_size(look.title_size);
    if look.title_bold {
        font.set_bold()
    } else {
        font.unset_bold()
    };
    if let Some(color) = look.title_color {
        font.set_color(color);
    }
    font
}

fn plot(kind: ChartKind, series: &[Series], two_axes: bool, look: &ChartLook) -> xl::Chart {
    let mut out = xl::Chart::new(match kind {
        ChartKind::Column => xl::ChartType::Column,
        ChartKind::ColumnStacked => xl::ChartType::ColumnStacked,
        ChartKind::ColumnPercent => xl::ChartType::ColumnPercentStacked,
        ChartKind::Bar => xl::ChartType::Bar,
        ChartKind::BarStacked => xl::ChartType::BarStacked,
        ChartKind::BarPercent => xl::ChartType::BarPercentStacked,
        ChartKind::Line => xl::ChartType::Line,
        ChartKind::Area => xl::ChartType::Area,
        ChartKind::AreaStacked => xl::ChartType::AreaStacked,
        ChartKind::Scatter => xl::ChartType::Scatter,
        ChartKind::Pie => xl::ChartType::Pie,
        ChartKind::Doughnut => xl::ChartType::Doughnut,
    });
    for one in series {
        let spec = out.add_series();
        spec.set_values(&range(&one.values)).set_secondary_axis(two_axes && one.second_axis);
        if let Some(categories) = &one.categories {
            spec.set_categories(&range(categories));
        } else if kind == ChartKind::Scatter {
            // The writer below us asks for these, and Excel numbers the points without them.
            let (row, col) = at0(CellPos::new(MAX_ROWS, MAX_COLS));
            spec.set_categories(&xl::ChartRange::new_from_range(
                &one.values.sheet,
                row,
                col,
                row,
                col,
            ));
        }
        match &one.name {
            SeriesName::Text(name) => spec.set_name(&patch::title(name)),
            SeriesName::Cell(cell) => spec.set_name(&range(cell)),
        };
        // One colour would make the slices of a pie look the same, so those take the colours
        // of their points, or the theme's.
        let sliced = matches!(kind, ChartKind::Pie | ChartKind::Doughnut);
        let is_stack = kind == ChartKind::ColumnStacked;
        if one.color.is_none() && (is_stack || kind == ChartKind::Line) {
            let mut format = xl::ChartFormat::new();
            spec.set_format(format.set_no_fill().set_no_line());
            if kind == ChartKind::Line {
                spec.set_marker(xl::ChartMarker::new().set_none());
            }
        }
        spec.delete_from_legend(!one.is_listed);
        if let Some(color) = one.color.filter(|_| !sliced) {
            let mut format = xl::ChartFormat::new();
            if kind == ChartKind::Line {
                let mut line = xl::ChartLine::new();
                line.set_color(color).set_width(look.line_width);
                spec.set_format(format.set_line(&line));
            } else {
                let mut fill = xl::ChartSolidFill::new();
                fill.set_color(color);
                if kind == ChartKind::Area {
                    // Areas lie over each other, so each is a line over a light fill.
                    fill.set_transparency(86);
                    let mut line = xl::ChartLine::new();
                    format.set_line(line.set_color(color).set_width(look.line_width));
                }
                format.set_solid_fill(&fill);
                if kind == ChartKind::Scatter {
                    let mut marker = xl::ChartMarker::new();
                    marker.set_type(xl::ChartMarkerType::Circle).set_format(&mut format);
                    spec.set_marker(&marker);
                } else {
                    spec.set_format(&mut format);
                }
            }
        }
        // Excel picks the colour by the sign itself, so it follows the numbers.
        if let Some(below) = one.below {
            spec.set_invert_if_negative_color(below);
        }
        let upright =
            matches!(kind, ChartKind::Column | ChartKind::ColumnStacked | ChartKind::ColumnPercent);
        if upright || is_bar(kind) {
            spec.set_gap(look.gap);
        }
        // The writer sets the points of an area as if they were columns, and Excel draws none there.
        if kind != ChartKind::Area && kind != ChartKind::AreaStacked {
            let point = |color: &Option<u32>| {
                let Some(color) = color else { return xl::ChartPoint::default() };
                let mut format = xl::ChartFormat::new();
                format.set_solid_fill(xl::ChartSolidFill::new().set_color(*color));
                if sliced {
                    format.set_border(xl::ChartLine::new().set_color(PAPER));
                }
                xl::ChartPoint::new().set_format(&mut format)
            };
            spec.set_points(&one.points.iter().map(point).collect::<Vec<_>>());
        }
        if one.labels {
            let mut label = xl::ChartDataLabel::new();
            // A slice says its part of the whole.
            if sliced {
                label.show_percentage()
            } else {
                label.show_value()
            };
            if let Some(format) = &one.label_format {
                label.set_num_format(format);
            }
            // These stand on their marks, and Excel would put those of a pie there or not as it sees fit.
            let is_inside = matches!(
                kind,
                ChartKind::Doughnut
                    | ChartKind::ColumnStacked
                    | ChartKind::BarStacked
                    | ChartKind::AreaStacked
            );
            if kind == ChartKind::Pie {
                label.set_position(xl::ChartDataLabelPosition::OutsideEnd);
            }
            let on = |fill: Option<u32>| match fill.filter(|_| is_inside) {
                Some(fill) => {
                    let [_, r, g, b] = fill.to_be_bytes();
                    let Rgb(r, g, b) = sheet_chart::ink(Rgb(r, g, b));
                    let mut font = font(look);
                    font.set_color(u32::from_be_bytes([0, r, g, b]));
                    font
                }
                None => font(look),
            };
            if is_inside && kind != ChartKind::AreaStacked && !one.points.is_empty() {
                let each = one
                    .points
                    .iter()
                    .map(|fill| label.clone().set_font(&on(fill.or(one.color))).to_custom());
                spec.set_custom_data_labels(&each.collect::<Vec<_>>());
            }
            if let Some(texts) = &one.texts {
                label.set_position(xl::ChartDataLabelPosition::Above);
                let each = texts.range.cells().map(|at| {
                    let (row, col) = at0(at);
                    let cell = xl::ChartRange::new_from_range(&texts.sheet, row, col, row, col);
                    label.clone().set_font(&font(look)).set_value(&cell).to_custom()
                });
                spec.set_custom_data_labels(&each.collect::<Vec<_>>());
            }
            spec.set_data_label(label.set_font(&on(one.color)));
        }
    }
    out
}

fn range(read: &ChartRange) -> xl::ChartRange {
    let ((row, col), (last_row, last_col)) = (at0(read.range.start), at0(read.range.end));
    xl::ChartRange::new_from_range(&read.sheet, row, col, last_row, last_col)
}
