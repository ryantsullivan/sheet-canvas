//! Waterfall charts: Excel's own, and those that an export of ours made of stacked columns.

use std::collections::BTreeMap;

use sheet_kit::ChartStyle;
use sheet_model::book::Book;
use sheet_model::cells::{CellLine, Content};
use sheet_model::files::{Axes, Axis, Chart, ChartKind, Legend, Series, SeriesName, V1, Way};
use sheet_model::reference::SheetRange;
use sheet_model::{CellPos, CellRange};

use crate::chart::{Read, across, axis, drawn, is_line, paragraphs, read_from};
use crate::looks::Looks;
use crate::xml::{Node, is_on, unescaped};

/// What the first cell of the sheet says that an export of ours puts the steps of its waterfalls on, and
/// the columns there. `sheet-export` writes them.
const ABOUT: &str = "The waterfall charts of this workbook draw these cells.";
const VALUE: u32 = 1;
const TOTAL: u32 = 5;
const CATEGORY: u32 = 12;

/// Whether a sheet with this first cell holds the steps.
pub fn is_steps(first: Option<&CellLine>) -> bool {
    first.is_some_and(|line| matches!(&line.content, Content::Text(text) if text == ABOUT))
}

/// The id of the sheet with the steps.
fn steps(book: &Book) -> Option<String> {
    let first = |id: &str| book.sheets.get(id)?.cells.cells.get(&CellPos::new(1, 1));
    let mut sheets = book.workbook.sheets.iter();
    sheets.find(|own| is_steps(first(&own.id))).map(|own| own.id.clone())
}

/// What a chart of ours drew before it was made of columns.
pub struct Own {
    pub name: Option<SeriesName>,
    pub values: String,
    pub totals: Vec<String>,
    /// Where the names of its bars are, when the sheet has them too.
    pub categories: Option<String>,
}

/// The cell that a formula shows, as an export of ours writes it.
fn shown(line: Option<&CellLine>) -> Option<SheetRange> {
    let Content::Formula(text) = &line?.content else { return None };
    text.strip_prefix("=IF(ISBLANK(")?.split_once("),\"\",")?.0.parse().ok()
}

/// The one row or column that these cells are, in any order.
fn whole(cells: &[SheetRange]) -> Option<SheetRange> {
    let mut all: Vec<CellPos> = cells.iter().map(|one| one.range.start).collect();
    all.sort_unstable_by_key(|at| (at.row, at.col));
    let sheet = cells.first()?.sheet.clone();
    let range = CellRange::new(*all.first()?, *all.last()?);
    let is_whole = cells.iter().all(|one| one.sheet == sheet)
        && (range.rows() == 1 || range.cols() == 1)
        && range.cells().eq(all);
    is_whole.then_some(SheetRange { sheet, range })
}

/// The cells of a waterfall by the block that its columns read, if the sheet still has it as it was written.
pub fn own(space: &Node, book: &Book, range: &dyn Fn(&str) -> Option<String>) -> Option<Own> {
    let sheet = steps(book)?;
    let first = space.find("barChart")?.child("ser")?.child("val")?;
    let at: SheetRange = range(read_from(first)?)?.parse().ok()?;
    if !at.sheet.eq_ignore_ascii_case(book.sheet_name(&sheet)) {
        return None;
    }
    let cells = &book.sheets.get(&sheet)?.cells.cells;
    let (first, last) = (at.range.start.row, at.range.end.row);
    let (mut read, mut names, mut marked) = (Vec::new(), Vec::new(), Vec::new());
    for row in first.. {
        let cell = |col| cells.get(&CellPos::new(row, col));
        let Some(from) = shown(cell(VALUE)) else {
            if row <= last {
                return None;
            }
            // After the block are the cells that a filter left out.
            break;
        };
        if cell(TOTAL).is_some() {
            marked.push(from.clone());
        }
        names.extend(shown(cell(CATEGORY)));
        read.push(from);
    }
    marked.sort_by_key(|one| (one.range.start.row, one.range.start.col));
    let totals = marked.iter().map(ToString::to_string).collect();
    let values = whole(&read)?.to_string();
    let categories = whole(&names).filter(|_| names.len() == read.len());
    let categories = categories.map(|names| names.to_string());
    let head = cells.get(&CellPos::new(at.range.start.row - 1, VALUE)).map(|line| &line.content);
    let name = match head {
        Some(Content::Formula(text)) => {
            let range = text[1..].parse::<SheetRange>().ok()?.to_string();
            Some(SeriesName::Cell { range, other: Default::default() })
        }
        Some(Content::Text(text)) if !text.is_empty() => Some(SeriesName::Text(text.to_string())),
        _ => None,
    };
    Some(Own { name, values, totals, categories })
}

/// The one series of a waterfall of ours, with the colour of its totals as it is drawn.
pub fn series(space: &Node, own: Own, looks: &Looks) -> Series {
    let columns: Vec<&Node> =
        space.find("barChart").map(|own| own.all("ser").collect()).unwrap_or_default();
    let kind = ChartKind::ColumnStacked;
    let color = |at: usize| columns.get(at).and_then(|node| drawn(node, kind, looks));
    let bad = looks.colors().same(&sheet_model::Color::token("danger"), looks.kit());
    // Those that stand out keep the colour of their kind of bar, and the others are paler.
    let mut lit = BTreeMap::new();
    for (at, node) in columns.iter().enumerate().skip(1) {
        let full = color(at);
        for point in node.all("dPt") {
            let Some(place) = point.child("idx").and_then(|own| own.whole("val")) else { continue };
            let is_full = drawn(point, kind, looks) == full;
            *lit.entry(place + 1).or_insert(true) &= is_full;
        }
    }
    let highlight = lit.into_iter().filter(|(_, is_lit)| *is_lit).map(|(at, _)| at).collect();
    Series {
        color: color(1),
        good: (color(3) == Some(bad)).then_some(Way::Down),
        labels: space.find("lineChart").is_some(),
        highlight,
        totals: own.totals,
        ..plain(own.name, own.values)
    }
}

fn plain(name: Option<SeriesName>, values: String) -> Series {
    Series {
        name,
        values,
        x: None,
        drawn_as: None,
        axis: None,
        color: None,
        labels: false,
        highlight: Vec::new(),
        slices: Default::default(),
        totals: Vec::new(),
        good: None,
        other: Default::default(),
    }
}

/// Takes the sheet with the steps out again when nothing reads it any more.
pub fn tidy(book: &mut Book) -> Option<String> {
    let id = steps(book)?;
    let name = book.sheet_name(&id).to_lowercase();
    let reads = |text: &str| text.to_lowercase().contains(&name);
    let of_chart = |chart: &Chart| {
        let series = chart.series.iter().map(|one| &one.values);
        series.chain(&chart.categories).any(|text| reads(text))
    };
    let others = book.sheets.iter().filter(|(own, _)| **own != id);
    let is_read = others
        .flat_map(|(_, sheet)| sheet.cells.cells.values())
        .any(|line| matches!(&line.content, Content::Formula(text) if reads(text)))
        || book.workbook.names.iter().any(|name| reads(&name.refers_to))
        || book.charts.values().any(of_chart);
    if is_read || book.sheets.len() == 1 {
        return None;
    }
    book.sheets.remove(&id);
    book.workbook.sheets.retain(|own| own.id != id);
    Some(id)
}

/// Reads a chart of the newer sort, or says what kind it is when there is none like it here.
pub fn newer(
    space: &Node,
    style: &ChartStyle,
    looks: &mut Looks,
    range: &dyn Fn(&str) -> Option<String>,
) -> Result<Read, &'static str> {
    let chart = space.child("chart").ok_or("one that cannot be read")?;
    let area = chart.child("plotArea").ok_or("one that cannot be read")?;
    let node = area.find("series").ok_or("one with nothing in it")?;
    match node.attr("layoutId") {
        Some("waterfall") => {}
        Some("treemap") => return Err("a treemap"),
        Some("sunburst") => return Err("a sunburst chart"),
        Some("boxWhisker") => return Err("a box and whisker chart"),
        Some("clusteredColumn" | "paretoLine") => return Err("a histogram"),
        Some("funnel") => return Err("a funnel chart"),
        Some("regionMap") => return Err("a map"),
        _ => return Err("a kind there is none of here"),
    }
    let mut lost = Vec::new();
    let id = node.val("dataId");
    let mut all = space.child("chartData").into_iter().flat_map(|own| own.all("data"));
    let data = all.find(|own| own.attr("id") == id).ok_or("one that cannot be read")?;
    let formula = |node: &Node| node.child("f").map(|f| f.text.trim().to_string());
    let values = data.child("numDim").and_then(formula).and_then(|text| range(&text));
    let values = values.filter(|range| is_line(range));
    let values = values.ok_or("one whose numbers are not one row or column of this workbook")?;
    let categories = data
        .child("strDim")
        .or_else(|| data.all("numDim").find(|own| own.attr("type") == Some("cat")));
    let categories = categories.and_then(|own| across(formula(own), range, &mut lost));
    let at: SheetRange = values.parse().map_err(|_| "one that cannot be read")?;
    let cell = |n: u32| {
        let mut start = at.range.start;
        match at.range.cols() > 1 {
            true => start.col += n,
            false => start.row += n,
        }
        at.range.contains(start).then(|| {
            SheetRange { sheet: at.sheet.clone(), range: CellRange::cell(start) }.to_string()
        })
    };
    let subtotals = node.at(&["layoutPr", "subtotals"]);
    let subtotals = subtotals.into_iter().flat_map(|own| own.all("idx"));
    let totals = subtotals.filter_map(|own| cell(own.whole("val")?)).collect();
    let said = node.at(&["tx", "txData"]);
    let name = said.and_then(formula).and_then(|text| range(&text)).filter(|range| is_line(range));
    let name = match name {
        Some(range) => Some(SeriesName::Cell { range, other: Default::default() }),
        None => said
            .and_then(|own| own.child("v"))
            .map(|v| SeriesName::Text(unescaped(v.text.trim())))
            .filter(|name| !matches!(name, SeriesName::Text(text) if text.is_empty())),
    };
    let labels = node.child("dataLabels").is_some_and(|own| {
        own.child("visibility").is_none_or(|own| own.flag("value") != Some(false))
    });
    if node.child("dataPt").is_some() {
        lost.push("the colors of single bars");
    }
    let own_color = drawn(node, ChartKind::Column, looks).filter(|color| {
        let usual = style.palette.first().map(|usual| looks.colors().same(usual, looks.kit()));
        // The theme's own first colour is nobody's choice.
        !crate::chart::is_accent(color) && Some(color) != usual.as_ref()
    });
    let title = chart.child("title").and_then(|title| {
        if let Some(rich) = title.at(&["tx", "rich"]) {
            return Some(paragraphs(rich).join(" "));
        }
        let text = title.at(&["tx", "txData", "v"])?;
        Some(unescaped(text.text.trim()))
    });
    let mut axes = Axes { category: None, value: None, secondary: None, other: Default::default() };
    for node in area.all("axis") {
        let is_value = node.child("valScaling").is_some();
        let mut own = axis(node, looks, &mut lost).unwrap_or(Axis {
            title: None,
            format: None,
            min: None,
            max: None,
            hidden: false,
            other: Default::default(),
        });
        own.hidden = node.attr("hidden").is_some_and(is_on);
        if let Some(scale) = node.child("valScaling") {
            (own.min, own.max) = (scale.number("min"), scale.number("max"));
        }
        let said = own.title.is_some() || own.format.is_some() || own.hidden;
        if said || own.min.is_some() || own.max.is_some() {
            *if is_value { &mut axes.value } else { &mut axes.category } = Some(own);
        }
    }
    let legend = match chart.child("legend").map(|own| own.attr("pos").unwrap_or("t")) {
        None => Legend::None,
        Some("b") => Legend::Bottom,
        Some("l" | "r") => Legend::Right,
        Some(_) => Legend::Top,
    };
    let chart = Chart {
        version: V1,
        kind: ChartKind::Waterfall,
        title: title.filter(|title| !title.is_empty()),
        subtitle: None,
        place: None,
        categories,
        series: vec![Series { totals, labels, color: own_color, ..plain(name, values) }],
        axes: (axes.category.is_some() || axes.value.is_some()).then_some(axes),
        legend: Some(legend),
        source: None,
        alt: None,
        other: Default::default(),
    };
    lost.sort_unstable();
    lost.dedup();
    Ok(Read { chart, lost })
}
