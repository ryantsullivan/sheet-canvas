//! Charts: the kinds that a workbook has, with their ranges, titles and axes.

use sheet_kit::ChartStyle;
use sheet_model::files::{
    Axes, Axis, AxisSide, Chart, ChartKind, Legend, Series, SeriesKind, SeriesName, V1, Way,
};
use sheet_model::reference::SheetRange;
use sheet_model::{CellRange, Color};

use crate::looks::Looks;
use crate::waterfall;
use crate::xml::{Node, unescaped};

/// A chart as read, with what it lost, in words that follow "without".
pub struct Read {
    pub chart: Chart,
    pub lost: Vec<&'static str>,
}

/// One set of marks in a chart, with the kind they are drawn as.
struct Plot<'a> {
    kind: ChartKind,
    node: &'a Node,
    is_second: bool,
}

/// Stands before the number of one of the theme's accents, until it is known whose colour it is.
const ACCENT: &str = "theme accent ";

const FLAT: [(&str, &str); 4] = [
    ("bar3DChart", "barChart"),
    ("line3DChart", "lineChart"),
    ("pie3DChart", "pieChart"),
    ("area3DChart", "areaChart"),
];

/// Reads a chart, or says what kind it is when there is none like it here.
pub fn read(
    space: &Node,
    style: &ChartStyle,
    looks: &mut Looks,
    range: &dyn Fn(&str) -> Option<String>,
    waterfall: Option<waterfall::Own>,
) -> Result<Read, &'static str> {
    let chart = space.child("chart").ok_or("one that cannot be read")?;
    let area = chart.child("plotArea").ok_or("one that cannot be read")?;
    let mut lost = Vec::new();
    let plots = plots(area, &mut lost)?;
    let kind = match &plots[..] {
        [] => return Err("one with nothing in it"),
        _ if waterfall.is_some() => ChartKind::Waterfall,
        [first, rest @ ..] if rest.iter().all(|plot| plot.kind == first.kind) => first.kind,
        plots => {
            let is_plain = |plot: &Plot| {
                matches!(plot.kind, ChartKind::Column | ChartKind::Line | ChartKind::Area)
            };
            if !plots.iter().all(is_plain) {
                return Err("one that puts kinds together that a chart here cannot");
            }
            ChartKind::Combo
        }
    };
    let mut series = Vec::new();
    let mut categories = None;
    if let Some(own) = waterfall {
        let first = plots[0].node.child("ser").and_then(|ser| ser.child("cat"));
        categories = match &own.categories {
            None => first.and_then(|cat| across(formula(cat), range, &mut lost)),
            own => own.clone(),
        };
        series.push((0, waterfall::series(space, own, looks)));
    }
    for plot in plots.iter().filter(|_| kind != ChartKind::Waterfall) {
        for node in plot.node.all("ser") {
            let one = one(node, plot, kind, style, looks, range, &mut lost)?;
            if kind != ChartKind::Scatter && categories.is_none() {
                let own = node.child("cat");
                categories = own.and_then(|cat| across(formula(cat), range, &mut lost));
            }
            series.push((node.child("order").and_then(|own| own.whole("val")).unwrap_or(0), one));
        }
    }
    if series.is_empty() {
        return Err("one with nothing in it");
    }
    series.sort_by_key(|(order, _)| *order);
    // The place of a series decides its colour, so one that has just that colour does not say it.
    let mut series: Vec<Series> = series.into_iter().map(|(_, one)| one).collect();
    for (at, one) in series.iter_mut().enumerate() {
        let usual = &style.palette[at % style.palette.len().max(1)];
        let usual = looks.colors().same(usual, looks.kit());
        one.color = match one.color.take() {
            Some(Color::Token(name)) if name.starts_with(ACCENT) => {
                let n = name[ACCENT.len()..].parse().unwrap_or(0);
                if n == at % 6 + 1 { None } else { looks.colors().accent(n) }
            }
            color => color.filter(|color| *color != usual),
        };
    }
    let mut words = title(chart, &series);
    let source = words.iter().position(|line| line.starts_with("Source: "));
    let source = source.map(|at| words.remove(at)["Source: ".len()..].to_string());
    let mut words = words.into_iter();
    let title = words.next();
    let subtitle: Vec<String> = words.collect();
    let axes = axes(area, &plots, looks, &mut lost);
    lost.sort_unstable();
    lost.dedup();
    let chart = Chart {
        version: V1,
        kind,
        title,
        subtitle: (!subtitle.is_empty()).then(|| subtitle.join(" ")),
        place: None,
        categories,
        series,
        axes: (axes.category.is_some() || axes.value.is_some() || axes.secondary.is_some())
            .then_some(axes),
        legend: Some(match chart.child("legend") {
            None => Legend::None,
            Some(own) => match own.val("legendPos").unwrap_or("r") {
                "t" => Legend::Top,
                "b" => Legend::Bottom,
                _ => Legend::Right,
            },
        }),
        source,
        alt: None,
        other: Default::default(),
    };
    Ok(Read { chart, lost })
}

fn plots<'a>(area: &'a Node, lost: &mut Vec<&'static str>) -> Result<Vec<Plot<'a>>, &'static str> {
    let mut plots = Vec::new();
    let mut first_axis = None;
    // Both may share their categories, so the axis of the values tells.
    let is_value = |id: &Option<&str>| {
        let mut axes = area.all("valAx");
        axes.any(|own| own.val("axId") == *id)
    };
    for node in area.children.iter().filter(|node| node.name.ends_with("Chart")) {
        let flat = FLAT.iter().find(|(own, _)| *own == node.name);
        if flat.is_some() {
            lost.push("depth");
        }
        let grouping = node.val("grouping").unwrap_or("standard");
        let kind = match (flat.map_or(node.name.as_str(), |(_, flat)| flat), grouping) {
            ("barChart", grouping) => match (node.val("barDir") == Some("bar"), grouping) {
                (true, "stacked") => ChartKind::BarStacked,
                (true, "percentStacked") => ChartKind::BarStacked100,
                (true, _) => ChartKind::Bar,
                (false, "stacked") => ChartKind::ColumnStacked,
                (false, "percentStacked") => ChartKind::ColumnStacked100,
                (false, _) => ChartKind::Column,
            },
            ("lineChart", "standard") => ChartKind::Line,
            ("areaChart", "standard") => ChartKind::Area,
            ("areaChart", "stacked") => ChartKind::AreaStacked,
            ("scatterChart", _) => ChartKind::Scatter,
            ("pieChart", _) => ChartKind::Pie,
            ("doughnutChart", _) => ChartKind::Doughnut,
            ("lineChart", _) => return Err("a stacked line chart"),
            ("areaChart", _) => return Err("an area chart of shares"),
            ("radarChart", _) => return Err("a radar chart"),
            ("bubbleChart", _) => return Err("a bubble chart"),
            ("stockChart", _) => return Err("a stock chart"),
            _ => return Err("a kind there is none of here"),
        };
        if node.child("ser").is_none() {
            continue;
        }
        // Each plot names its axes, and one with others than the first is on the second.
        let ids = node.all("axId").map(|own| own.attr("val"));
        let own = ids.filter(is_value).last().flatten();
        let is_second = *first_axis.get_or_insert(own) != own;
        plots.push(Plot { kind, node, is_second });
    }
    Ok(plots)
}

/// The range that a part such as `<c:val>` reads.
pub fn read_from(node: &Node) -> Option<&str> {
    let source = node.children.iter().find(|own| own.name.ends_with("Ref"))?;
    Some(source.child("f")?.text.trim())
}

fn formula(node: &Node) -> Option<String> {
    read_from(node).map(str::to_string)
}

/// Whether a colour is the theme's own, and not one that somebody chose.
pub fn is_accent(color: &Color) -> bool {
    matches!(color, Color::Token(name) if name.starts_with(ACCENT))
}

pub fn is_line(range: &str) -> bool {
    range.parse::<SheetRange>().is_ok_and(|at| at.range.rows() == 1 || at.range.cols() == 1)
}

/// The cells of the categories. Of several levels, the one nearest to the axis.
pub fn across(
    formula: Option<String>,
    range: &dyn Fn(&str) -> Option<String>,
    lost: &mut Vec<&'static str>,
) -> Option<String> {
    let found = formula.and_then(|text| range(&text));
    let Some(found) = found else {
        lost.push("its category labels");
        return None;
    };
    if is_line(&found) {
        return Some(found);
    }
    let SheetRange { sheet, range: CellRange { mut start, end } } = found.parse().ok()?;
    lost.push("the outer level of its categories");
    // Levels lie beside each other in columns when there are more rows than that.
    let is_upright = end.row - start.row >= end.col - start.col;
    if is_upright {
        start.col = end.col
    } else {
        start.row = end.row
    }
    Some(SheetRange { sheet, range: CellRange::new(start, end) }.to_string())
}

fn one(
    node: &Node,
    plot: &Plot,
    kind: ChartKind,
    style: &ChartStyle,
    looks: &Looks,
    range: &dyn Fn(&str) -> Option<String>,
    lost: &mut Vec<&'static str>,
) -> Result<Series, &'static str> {
    let is_scatter = kind == ChartKind::Scatter;
    let is_round = matches!(kind, ChartKind::Pie | ChartKind::Doughnut);
    let values = node.child(if is_scatter { "yVal" } else { "val" });
    let values = values.and_then(read_from).and_then(range).filter(|range| is_line(range));
    let values = values.ok_or("one whose numbers are not one row or column of this workbook")?;
    let x = node.child("xVal").and_then(read_from).and_then(range).filter(|range| is_line(range));
    if is_scatter && node.child("xVal").is_some() && x.is_none() {
        return Err("one whose numbers are not one row or column of this workbook");
    }
    let name = node.child("tx").and_then(|tx| {
        let cell = read_from(tx).and_then(range).filter(|range| is_line(range));
        if let Some(range) = cell {
            return Some(SeriesName::Cell { range, other: Default::default() });
        }
        let text = tx.child("v").or_else(|| tx.find("pt")?.child("v"));
        text.map(|v| SeriesName::Text(unescaped(v.text.trim())))
    });
    let own = drawn(node, plot.kind, looks);
    // Only these are coloured by their sign here. Excel keeps the setting when a chart becomes another.
    let is_plain = matches!(kind, ChartKind::Column | ChartKind::Bar | ChartKind::Combo)
        && matches!(plot.kind, ChartKind::Column | ChartKind::Bar);
    let good = if is_plain { good(node, &own, looks) } else { None };
    let labels = node.child("dLbls").or_else(|| plot.node.child("dLbls"));
    let is_shown =
        |name: &str| labels.is_some_and(|own| own.val(name).is_some_and(crate::xml::is_on));
    for (part, words) in [("trendline", "its trend line"), ("errBars", "its error bars")] {
        if node.child(part).is_some() {
            lost.push(words);
        }
    }
    Ok(Series {
        name,
        values,
        x,
        drawn_as: (kind == ChartKind::Combo).then_some(match plot.kind {
            ChartKind::Line => SeriesKind::Line,
            ChartKind::Area => SeriesKind::Area,
            _ => SeriesKind::Column,
        }),
        axis: plot.is_second.then_some(AxisSide::Secondary),
        highlight: match good {
            _ if is_round => Vec::new(),
            Some(_) => bright(node),
            None => lit(node, plot.kind, &own, style, looks),
        },
        color: own.filter(|_| !is_round && good.is_none()),
        slices: Default::default(),
        totals: Vec::new(),
        good,
        labels: is_shown("showVal") || is_shown("showPercent"),
        other: Default::default(),
    })
}

/// Which way is good for a series whose colour depends on the sign, when it has the kit's two for that.
fn good(node: &Node, above: &Option<Color>, looks: &Looks) -> Option<Way> {
    node.val("invertIfNegative").filter(|on| crate::xml::is_on(on))?;
    let below = node.child("extLst")?.find("invertSolidFillFmt")?.find("solidFill")?;
    let below = looks.colors().drawn(below)?;
    let kit = |name: &str| looks.colors().same(&Color::token(name), looks.kit());
    let (good, bad) = (kit("success"), kit("danger"));
    match above.as_ref()? {
        above if *above == good && below == bad => Some(Way::Up),
        above if *above == bad && below == good => Some(Way::Down),
        _ => None,
    }
}

/// The colour of a series or a point: its line for a line, its fill for anything else.
pub fn drawn(node: &Node, kind: ChartKind, looks: &Looks) -> Option<Color> {
    let own = node.child("spPr");
    let line = |own: &Node| own.at(&["ln", "solidFill"]).cloned();
    let fill = |own: &Node| own.child("solidFill").cloned();
    let dot = || node.at(&["marker", "spPr"]).and_then(fill);
    let found = match kind {
        ChartKind::Line => own.and_then(line).or_else(dot),
        ChartKind::Scatter => dot().or_else(|| own.and_then(line)),
        _ => own.and_then(fill).or_else(|| own.and_then(line)),
    };
    let found = found?;
    // The theme's own colours are told from others by their name, so that they can follow the kit.
    let named = found.child("schemeClr").filter(|own| own.children.is_empty());
    match named.and_then(|own| own.attr("val")?.strip_prefix("accent")) {
        Some(n) => Some(Color::Token(format!("{ACCENT}{n}"))),
        None => looks.colors().drawn(&found),
    }
}

/// The points that stand out in a series that is coloured by its sign: those without a paler colour of
/// their own, when others have one.
fn bright(node: &Node) -> Vec<u32> {
    let pale: Vec<u32> = node
        .all("dPt")
        .filter(|point| point.child("spPr").is_some())
        .filter_map(|point| Some(point.child("idx")?.whole("val")? + 1))
        .collect();
    let count = node.child("val").and_then(|val| val.find("ptCount")?.whole("val"));
    match pale.is_empty() {
        true => Vec::new(),
        false => (1..=count.unwrap_or(0)).filter(|at| !pale.contains(at)).collect(),
    }
}

/// The points that stand out from the others of their series, counted from 1.
fn lit(
    node: &Node,
    kind: ChartKind,
    own: &Option<Color>,
    style: &ChartStyle,
    looks: &Looks,
) -> Vec<u32> {
    let points = node.all("dPt").filter_map(|point| {
        let color = drawn(point, kind, looks)
            .or_else(|| looks.colors().drawn(point.at(&["marker", "spPr", "solidFill"])?))?;
        Some((point.child("idx")?.whole("val")? + 1, color))
    });
    let points: Vec<(u32, Color)> =
        points.filter(|(_, color)| Some(color) != own.as_ref()).collect();
    let kit = |color: &Color| looks.colors().same(color, looks.kit());
    let (bright, dull) = (kit(&style.highlight), kit(&style.muted));
    let is_ours = points.iter().any(|(_, color)| *color == bright);
    let one_color = points.windows(2).all(|two| two[0].1 == two[1].1);
    let lit = points.iter().filter(|(_, color)| match is_ours {
        true => *color == bright,
        false => one_color && *color != dull,
    });
    lit.map(|(at, _)| *at).collect()
}

/// The lines of the title. Excel names a chart with one series after it when it has none of its own.
fn title(chart: &Node, series: &[Series]) -> Vec<String> {
    let Some(own) = chart.child("title") else { return Vec::new() };
    if let Some(rich) = own.at(&["tx", "rich"]) {
        return paragraphs(rich);
    }
    if let Some(cached) = own.child("tx").and_then(|tx| tx.find("pt")?.child("v")) {
        return vec![unescaped(cached.text.trim())];
    }
    let mut nodes = Vec::new();
    chart.each(&mut |node| nodes.extend((node.name == "ser").then_some(node)));
    match (&nodes[..], series) {
        ([one], [_]) => {
            let name =
                one.child("tx").and_then(|tx| tx.child("v").or_else(|| tx.find("pt")?.child("v")));
            name.map(|v| unescaped(v.text.trim())).into_iter().collect()
        }
        _ => Vec::new(),
    }
}

pub fn paragraphs(rich: &Node) -> Vec<String> {
    let line = |p: &Node| {
        let runs = p.children.iter().filter_map(|run| match run.name.as_str() {
            "br" => Some(" "),
            _ => run.child("t").map(|t| t.text.as_str()),
        });
        runs.collect::<String>().trim().to_string()
    };
    rich.all("p").map(line).filter(|line| !line.is_empty()).collect()
}

fn axes(area: &Node, plots: &[Plot], looks: &mut Looks, lost: &mut Vec<&'static str>) -> Axes {
    let mut out = Axes { category: None, value: None, secondary: None, other: Default::default() };
    for plot in plots {
        let ids: Vec<&str> = plot.node.all("axId").filter_map(|own| own.attr("val")).collect();
        for (at, id) in ids.iter().enumerate() {
            // The plots name the axes as well.
            let mut axes = area.children.iter().filter(|own| own.name.ends_with("Ax"));
            let Some(node) = axes.find(|own| own.val("axId") == Some(id)) else { continue };
            let is_across =
                if plot.kind == ChartKind::Scatter { at == 0 } else { node.name != "valAx" };
            let place = match (is_across, plot.is_second) {
                (true, false) => &mut out.category,
                (false, false) => &mut out.value,
                (false, true) => &mut out.secondary,
                // The categories of the second axis are the same, out of sight.
                (true, true) => continue,
            };
            let is_turned = node.child("scaling").and_then(|own| own.val("orientation"));
            let is_turned = is_turned == Some("maxMin");
            // Excel puts the first bar at the bottom unless its axis is turned, and here it is on top.
            let is_bar = matches!(
                plot.kind,
                ChartKind::Bar | ChartKind::BarStacked | ChartKind::BarStacked100
            );
            if is_bar && is_across && !is_turned {
                lost.push("its order, which went from the bottom up");
            } else if is_turned && !(is_bar && is_across) {
                lost.push("its turned axis");
            }
            if place.is_none() {
                *place = axis(node, looks, lost);
            }
        }
    }
    out
}

pub fn axis(node: &Node, looks: &mut Looks, lost: &mut Vec<&'static str>) -> Option<Axis> {
    let scale = |name: &str| node.child("scaling")?.child(name)?.number("val");
    if scale("logBase").is_some() {
        lost.push("its logarithmic scale");
    }
    let format = node.child("numFmt").filter(|own| own.flag("sourceLinked") != Some(true));
    let format = format.and_then(|own| own.attr("formatCode")).map(str::to_string);
    let title = node.at(&["title", "tx", "rich"]).map(|rich| paragraphs(rich).join(" "));
    let is_value = node.name == "valAx";
    let axis = Axis {
        title: title.filter(|title| !title.is_empty()),
        format: format.and_then(|code| looks.format(&code)),
        min: scale("min").filter(|_| is_value),
        max: scale("max").filter(|_| is_value),
        hidden: node.val("delete").is_some_and(crate::xml::is_on),
        other: Default::default(),
    };
    let is_plain = axis.title.is_none()
        && axis.format.is_none()
        && axis.min.is_none()
        && axis.max.is_none()
        && !axis.hidden;
    (!is_plain).then_some(axis)
}
