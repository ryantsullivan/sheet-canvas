//! The PivotTables of a file as pivots, which follow their data by themselves.
//!
//! Excel can lay out, group and filter a PivotTable in more ways than a pivot here. So one becomes a
//! pivot only when that shows the same groups and the same numbers in the same cells as the file. Every
//! other one stays the values it showed, and is named with the reason.

use std::collections::{HashMap, HashSet};

use sheet_data::pivot::{Keys, MOST_COLUMNS};
use sheet_data::{Datum, Grid, Known, Tally, header, plan};
use sheet_model::book::{Book, Sheet};
use sheet_model::calc::{CellRef, RangeRef};
use sheet_model::cells::{CellLine, Cells, Content};
use sheet_model::files::{
    Aggregate, Chart, ConditionalRule, FilterValue, InputValue, Item, Op, Operand, Pivot,
    PivotField, PivotFilter, PivotSort, PivotValue, SeriesName, Table, V1,
};
use sheet_model::formula::{escaped_column, shift};
use sheet_model::reference::{SheetRange, is_name};
use sheet_model::{CellPos, CellRange, CellValue, Date, MAX_COLS, MAX_ROWS};
use sheet_trace::Graph;
use sheet_trace::parse::{self, Kind};

use crate::Import;
use crate::check::{Steps, is_same, moving};
use crate::formula::spelled;
use crate::workbook::{VALUES, new_id, some};
use crate::xml::{Node, unescaped};

/// How a group without a value reads, here and in Excel.
const BLANK: &str = "(blank)";
/// The column of a field that stands for the values, when there are several.
const VALUES_FIELD: i64 = -2;
/// The same in what a sort refers to, where it has no sign.
const VALUES_REFERENCE: &str = "4294967294";

type Why = &'static str;
const UNREAD: Why = "its data cannot be read";

/// Where a PivotTable gets its rows.
#[derive(Clone, Debug, PartialEq)]
enum Source {
    /// A table or a name of the workbook, and the sheet that the name belongs to, if to one.
    Named(String, Option<String>),
    Range(SheetRange),
}

/// A field to group by, by its place in the source.
#[derive(Clone, Debug, PartialEq)]
struct Field {
    column: usize,
    label: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
struct Shown {
    column: usize,
    how: Aggregate,
    label: String,
}

/// The groups that a filter lets through, or those that it does not.
#[derive(Clone, Debug, PartialEq)]
struct Filter {
    column: usize,
    op: Op,
    values: Vec<InputValue>,
    /// The cell where a person chooses the one value.
    cell: Option<CellPos>,
}

/// What a PivotTable asks for.
#[derive(Clone, Debug, PartialEq)]
struct Asked {
    source: Source,
    /// The names of its source's columns when it was last refreshed.
    columns: Vec<String>,
    rows: Vec<Field>,
    across: Option<Field>,
    values: Vec<Shown>,
    filters: Vec<Filter>,
    totals: bool,
    /// The value that sorts the rows, and whether the most comes first.
    sort: Option<(usize, bool)>,
    /// What a person typed over "Row Labels", which only some layouts show.
    caption: Option<String>,
    /// The row of its headers.
    header: u32,
}

/// A PivotTable of the file.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    sheet: String,
    name: String,
    /// All that it covers but its page fields.
    range: CellRange,
    asked: Result<Asked, Why>,
}

impl Found {
    /// One whose own description cannot be read.
    pub fn unread(sheet: &str, name: &str) -> Self {
        let range = CellRange::cell(CellPos::new(1, 1));
        let asked = Err("it cannot be read");
        Self { sheet: sheet.to_string(), name: name.to_string(), range, asked }
    }

    /// Reads one. `cache` says where its rows come from, and `renamed` gives the name that a table or a
    /// name of the file has here.
    pub fn read(
        sheet: &str,
        name: &str,
        range: CellRange,
        (node, cache): (&Node, Option<&Node>),
        renamed: impl Fn(&str) -> Option<String>,
    ) -> Self {
        let asked = cache.ok_or(UNREAD);
        let asked = asked.and_then(|cache| asked_for(node, cache, range, renamed));
        Self { sheet: sheet.to_string(), name: name.to_string(), range, asked }
    }
}

/// What the items of a field stand for: the values that the cache lists for its column.
fn items(cache: &Node) -> Vec<Option<InputValue>> {
    let shared = cache.child("sharedItems").map(|own| &own.children[..]).unwrap_or_default();
    let read = |item: &Node| {
        let own = item.attr("v").map(unescaped)?;
        match item.name.as_str() {
            "s" => Some(InputValue::Text(own)),
            "n" => own.trim().parse().ok().filter(|n: &f64| n.is_finite()).map(InputValue::Number),
            "b" => Some(InputValue::Bool(crate::xml::is_on(&own))),
            "d" => {
                let own = own.trim_end_matches('Z');
                let day = own.strip_suffix("T00:00:00").unwrap_or(own).parse::<Date>().ok()?;
                Some(InputValue::Date { date: day, other: Default::default() })
            }
            _ => None,
        }
    };
    shared.iter().map(read).collect()
}

fn asked_for(
    node: &Node,
    cache: &Node,
    range: CellRange,
    renamed: impl Fn(&str) -> Option<String>,
) -> Result<Asked, Why> {
    let from = cache.child("cacheSource").and_then(|own| own.child("worksheetSource"));
    let from = from.filter(|own| own.link().is_none());
    let from = from.ok_or("its data is not in the file's own cells")?;
    let source = match (from.attr("name"), from.attr("ref"), from.attr("sheet")) {
        (Some(name), ..) => {
            let name = unescaped(name);
            Source::Named(renamed(&name).unwrap_or(name), from.attr("sheet").map(unescaped))
        }
        (_, Some(cells), Some(sheet)) => Source::Range(SheetRange {
            sheet: unescaped(sheet),
            range: cells.parse().map_err(|_| UNREAD)?,
        }),
        _ => return Err(UNREAD),
    };
    let caches: Vec<&Node> =
        cache.child("cacheFields").into_iter().flat_map(|own| own.all("cacheField")).collect();
    let fields: Vec<&Node> =
        node.child("pivotFields").into_iter().flat_map(|own| own.all("pivotField")).collect();
    let is_there = |at: i64| -> Result<usize, Why> {
        let at = usize::try_from(at).map_err(|_| "one of its fields cannot be read")?;
        let own = caches.get(at).ok_or("one of its fields cannot be read")?;
        if own.attr("formula").is_some() || own.flag("databaseField") == Some(false) {
            return Err("it has a field that Excel works out itself");
        }
        if own.child("fieldGroup").is_some_and(|group| group.child("groupItems").is_some()) {
            return Err("it puts dates, numbers or items together in groups of its own");
        }
        Ok(at)
    };
    let on = |list: &str, field: &str, own: &str| -> Vec<i64> {
        let all = node.child(list).into_iter().flat_map(|list| list.all(field));
        all.map(|one| one.attr(own).and_then(|at| at.trim().parse().ok()).unwrap_or(-1)).collect()
    };
    if fields.iter().any(|own| own.is_on("autoShow") && own.attr("axis").is_some()) {
        return Err("it shows only its first or last groups");
    }
    let field = |at: i64| {
        let column = is_there(at)?;
        let label = fields.get(column).and_then(|own| own.attr("name")).map(unescaped);
        let label = label.map(|own| own.trim().to_string()).filter(|own| !own.is_empty());
        Ok(Field { column, label })
    };
    if node.child("filters").is_some_and(|own| !own.children.is_empty()) {
        return Err("it filters its groups by their values or labels");
    }

    let on_rows = on("rowFields", "field", "x");
    if on_rows.contains(&VALUES_FIELD) {
        return Err("it has its values below each other");
    }
    let rows = on_rows.into_iter().map(field).collect::<Result<Vec<_>, _>>()?;
    let mut on_columns = on("colFields", "field", "x");
    on_columns.retain(|at| *at != VALUES_FIELD);
    let across = on_columns.first().copied().map(field).transpose()?;

    let mut values = Vec::new();
    for own in node.child("dataFields").into_iter().flat_map(|own| own.all("dataField")) {
        let column = is_there(own.whole("fld").map_or(-1, i64::from))?;
        let how = match (own.attr("subtotal"), own.attr("showDataAs")) {
            (None | Some("sum"), Some("percentOfTotal")) => Aggregate::Share,
            (_, Some(way)) if way != "normal" => {
                return Err("it shows its values in relation to others");
            }
            (None | Some("sum"), _) => Aggregate::Sum,
            (Some("count"), _) => Aggregate::Count,
            (Some("average"), _) => Aggregate::Average,
            (Some("min"), _) => Aggregate::Min,
            (Some("max"), _) => Aggregate::Max,
            _ => return Err("it works out something else than a sum, a count or an average"),
        };
        // The newer ways of showing a value stand in its extension.
        let mut is_related = false;
        own.each(&mut |more| is_related |= more.attr("pivotShowAs").is_some());
        if is_related {
            return Err("it shows its values in relation to others");
        }
        let label = unescaped(own.attr("name").unwrap_or_default());
        values.push(Shown { column, how, label });
    }
    if values.is_empty() {
        return Err("it has no values");
    }
    if on_columns.len() > 1 || across.is_some() && values.len() > 1 {
        return Err("it has more than one row of headers");
    }
    let in_steps = |field: &Field| {
        let own = fields.get(field.column);
        own.is_none_or(|own| {
            own.flag("outline") != Some(false) || own.flag("defaultSubtotal") != Some(false)
        })
    };
    if rows.len() > 1 && rows[..rows.len() - 1].iter().any(in_steps) {
        return Err("its groups stand in an outline or have subtotals");
    }

    // The page fields stand above the table with a free row between, one below the other.
    let pages: Vec<&Node> =
        node.child("pageFields").into_iter().flat_map(|own| own.all("pageField")).collect();
    let is_plain = node.whole("pageWrap").unwrap_or(0) == 0 && !node.is_on("pageOverThenDown");
    let first = range.start.row.checked_sub(1 + pages.len() as u32).filter(|row| *row > 0);
    let mut filters = Vec::new();
    for (i, page) in (0..).zip(&pages) {
        let column = is_there(page.attr("fld").and_then(|at| at.parse().ok()).unwrap_or(-1))?;
        let Some(item) = page.whole("item") else { continue };
        let own = fields.get(column).and_then(|own| own.child("items"));
        let own = own.and_then(|own| own.all("item").nth(item as usize)?.whole("x"));
        let value = own.and_then(|at| items(caches[column]).into_iter().nth(at as usize)?);
        let value = value.ok_or("it is filtered by something that cannot be read")?;
        let cell = first.filter(|_| is_plain).map(|row| CellPos::new(row + i, range.start.col + 1));
        filters.push(Filter { column, op: Op::Equal, values: vec![value], cell });
    }
    for (column, own) in fields.iter().enumerate() {
        let all = own.child("items").into_iter().flat_map(|own| own.all("item"));
        let all: Vec<_> = all.filter_map(|own| Some((own.whole("x")?, own.is_on("h")))).collect();
        if !all.iter().any(|(_, hidden)| *hidden) || filters.iter().any(|own| own.column == column)
        {
            continue;
        }
        if own.attr("axis").is_none() {
            return Err("it hides items of a field that it does not show, as a slicer does");
        }
        let column = is_there(column as i64)?;
        let names = items(caches[column]);
        let those = |hidden: bool| -> Option<Vec<InputValue>> {
            let own = all.iter().filter(|(_, is)| *is == hidden);
            own.map(|(at, _)| names.get(*at as usize).cloned().flatten()).collect()
        };
        // Excel leaves out what is new as well, unless it is told to let it in.
        let lets_in = own.is_on("includeNewItemsInFilter");
        let op = if lets_in { Op::NotEqual } else { Op::Equal };
        let values = those(lets_in);
        let values = values.ok_or("it is filtered by empty cells, or by what cannot be read")?;
        filters.push(Filter { column, op, values, cell: None });
    }

    let ends = |list: &str, otherwise: &str| match node.child(list) {
        Some(list) => list.all("i").any(|own| own.attr("t") == Some("grand")),
        None => node.flag(otherwise) != Some(false),
    };
    let below = !rows.is_empty() && ends("rowItems", "colGrandTotals");
    if across.is_some() && below != ends("colItems", "rowGrandTotals") {
        return Err("it has totals on one side only");
    }
    let sort = match &rows[..] {
        [only] => sorted(fields.get(only.column).copied(), values.len())?,
        _ => None,
    };
    for own in rows.iter().filter(|_| rows.len() > 1).chain(&across) {
        // Only the rows of a single field can go by a value here.
        if sorted(fields.get(own.column).copied(), values.len())?.is_some() {
            return Err("it sorts one of several fields by its values");
        }
    }
    let first = node.child("location").and_then(|own| own.whole("firstDataRow")).unwrap_or(1);
    let names = caches.iter().map(|own| unescaped(own.attr("name").unwrap_or_default()));
    Ok(Asked {
        source,
        columns: names.collect(),
        rows,
        across,
        values,
        filters,
        totals: below,
        sort,
        caption: node.attr("rowHeaderCaption").map(unescaped),
        header: range.start.row.saturating_add(first.saturating_sub(1)),
    })
}

/// The value that a field is sorted by, and whether the most comes first.
fn sorted(field: Option<&Node>, values: usize) -> Result<Option<(usize, bool)>, Why> {
    let Some((field, way)) = field.and_then(|own| Some((own, own.attr("sortType")?))) else {
        return Ok(None);
    };
    let is_down = way == "descending";
    let Some(scope) = field.child("autoSortScope").filter(|_| way != "manual") else {
        return if is_down { Err("it has its groups from last to first") } else { Ok(None) };
    };
    let mut by = Vec::new();
    scope.each(&mut |own| {
        if own.name == "reference" {
            by.push((own.attr("field") == Some(VALUES_REFERENCE), own.child("x")));
        }
    });
    match by[..] {
        [(true, Some(at))] => {
            let at = at.whole("v").unwrap_or(0) as usize;
            if at < values { Ok(Some((at, is_down))) } else { Err("it is sorted by what is gone") }
        }
        _ => Err("it is sorted by one of its columns"),
    }
}

/// The cells of the workbook with the values that the file has for them.
struct Values<'a> {
    import: &'a Import,
    sheets: HashMap<String, Cells>,
    /// Names that formulas use and that nothing has, in lowercase. Those stay errors.
    lost: &'a HashSet<String>,
}

impl Values<'_> {
    fn know(&mut self, sheet: &str) {
        if !self.sheets.contains_key(sheet) {
            let own = self.import.book.sheets.get(sheet);
            let cells = own.map(|own| own.cells.expand()).unwrap_or_default();
            self.sheets.insert(sheet.to_string(), cells);
        }
    }

    fn line(&self, sheet: &str, at: CellPos) -> Option<&CellLine> {
        self.sheets.get(sheet)?.get(&at)
    }

    fn at(&self, sheet: &str, at: CellPos) -> CellValue {
        match self.line(sheet, at).map(|line| &line.content) {
            None | Some(Content::Blank | Content::Formula(_)) => {
                let saved = self.import.saved.get(sheet).and_then(|own| own.get(&at));
                saved.cloned().unwrap_or(CellValue::Blank)
            }
            Some(Content::Number(n)) => CellValue::Number(*n),
            Some(Content::Text(text)) => CellValue::Text(text.to_string()),
            Some(Content::Bool(is)) => CellValue::Bool(*is),
            Some(Content::Date(date)) => CellValue::Number(date.serial()),
            Some(Content::Error(error)) => CellValue::Error { error: *error },
        }
    }
}

/// The rows that a pivot reads.
#[derive(Clone)]
struct From {
    sheet: String,
    table: Table,
    range: CellRange,
    /// Whether the table is not in the workbook yet.
    is_new: bool,
}

/// One that can be a pivot.
struct Ready {
    pivot: Pivot,
    from: From,
    shown: Look,
}

/// How a pivot stands in the cells of its PivotTable.
struct Look {
    changes: Vec<Change>,
    columns: Vec<String>,
    /// Its groups have the number formats that they have in the file.
    is_alike: bool,
    /// Its groups, without the headers and the total.
    groups: CellRange,
}

/// A cell that shows something else in the pivot than in the PivotTable.
struct Change {
    at: CellPos,
    was: CellValue,
    /// It is a header that another one takes the place of, and no total.
    is_label: bool,
}

impl Change {
    fn new(at: CellPos, was: &CellValue, is_label: bool) -> Self {
        // Every header here is a text, which a lookup of a number does not find.
        let is_label = is_label && matches!(was, CellValue::Text(_));
        Self { at, was: was.clone(), is_label }
    }

    /// The text it had.
    fn text(&self) -> Option<&String> {
        match &self.was {
            CellValue::Text(own) => Some(own),
            _ => None,
        }
    }
}

impl Import {
    /// Makes pivots of the PivotTables that would show the same, and puts them in place of their cells.
    pub fn with_pivots(mut self) -> Self {
        let found = std::mem::take(&mut self.tables);
        if found.is_empty() {
            return self;
        }
        let (mut made, mut left, mut new) = (Vec::new(), Vec::new(), Vec::new());
        let mut fixed = Vec::new();
        let mut sheets = HashMap::new();
        let graph = Graph::build(&self.book.calc());
        let ids: Vec<String> = self.book.workbook.sheets.iter().map(|own| own.id.clone()).collect();
        let steps = Steps::new(&graph, &ids, &self.arrays, &self.saved);
        let restless = moving(&self.book.calc(), &graph, &|at| steps.after(at));
        let mut lost: HashSet<String> = HashSet::new();
        let lose = |own: &String| own.to_lowercase();
        lost.extend(graph.formulas().flat_map(|(_, own)| &own.unknown).map(lose));
        for (sheet, id) in (0..).zip(&ids) {
            for rule in self.book.sheets.get(id).into_iter().flat_map(rules) {
                let at = CellRef { sheet, cell: rule.range.start };
                let read = rule.formulas.iter().flat_map(|own| graph.read(own, at).unknown);
                lost.extend(read.map(|own| lose(&own)));
            }
        }
        let is_open = graph.formulas().any(|(_, own)| own.dynamic);
        let mut flows: Vec<Flow> = Vec::new();
        let mut feeds = Vec::new();
        for one in &found {
            let mut values =
                Values { import: &self, sheets: std::mem::take(&mut sheets), lost: &lost };
            let ready = one.ready(&mut values).and_then(|ready| {
                let index = |id: &str| ids.iter().position(|own| own == id).map(|at| at as u32);
                let sheet = index(&one.sheet).ok_or(UNREAD)?;
                let place = |range| RangeRef { sheet, range };
                let room = one.room(&ready.pivot, &found, &values);
                let fills: Vec<_> = room.into_iter().chain([one.range]).map(place).collect();
                let from = &ready.from;
                let from = RangeRef { sheet: index(&from.sheet).ok_or(UNREAD)?, range: from.range };
                if is_open {
                    return Err(
                        "a formula finds its cells as it runs, as INDIRECT does, and may read it",
                    );
                }
                if reaches(&graph, &steps, &flows, &fills, from) {
                    return Err(
                        "its data depends on what it shows, or on the cells it may grow into",
                    );
                }
                let is_in = |at: &CellRef| at.sheet == from.sheet && from.range.contains(at.cell);
                if restless.iter().any(is_in) {
                    return Err("its data can change each time it is calculated, or every day");
                }
                if is_missed(&graph, sheet, &ready.shown.changes)
                    || is_ruled(&graph, &self.book, sheet, &ready.shown.changes)
                {
                    return Err(
                        "formulas or rules read its labels or empty cells, and a pivot has others",
                    );
                }
                feeds.push((ready.from.sheet.clone(), from.range, one.sheet.clone(), one.range));
                flows.push(Flow { reads: from, fills });
                Ok(ready)
            });
            sheets = values.sheets;
            match ready {
                Err(why) => left.push(format!("{} ({why})", one.name)),
                Ok(Ready { pivot, from, shown }) => {
                    if from.is_new {
                        let id = new_id(&from.table.name, "table", |id| {
                            self.book.tables.contains_key(id)
                        });
                        new.push(format!("{} as {}", from.table.range, from.table.name));
                        self.book.tables.insert(id, from.table);
                    }
                    let is_in = |at: &CellPos| one.range.contains(*at);
                    if let Some(own) = self.book.sheets.get_mut(&one.sheet) {
                        // What looks the same is one run, which can go on beside it.
                        own.cells.paste(&[(one.range, Cells::new())]);
                    }
                    if let Some(own) = sheets.get_mut(&one.sheet) {
                        own.retain(|at, _| !is_in(at));
                    }
                    let title = self.book.sheet_name(&one.sheet).to_string();
                    for (id, chart) in &mut self.book.charts {
                        if follow(chart, &title, &one.range, &pivot.name, &shown) {
                            let title = chart.title.as_deref().unwrap_or(id);
                            fixed.push(format!("{title} over {}", pivot.name));
                        }
                    }
                    let id = new_id(&pivot.name, "pivot", |id| self.book.pivots.contains_key(id));
                    made.push(pivot.name.clone());
                    self.book.pivots.insert(id, pivot);
                }
            }
        }
        self.feeds = feeds;
        self.notes.retain(|note| note != VALUES);
        if !made.is_empty() {
            self.notes.push(format!(
                "PivotTables became pivots, which follow their data without a refresh: {}.",
                some(&made)
            ));
        }
        if !new.is_empty() {
            self.notes.push(format!(
                "Pivots read tables, so these cells became one each: {}. New rows count once their table \
                 reaches to them.",
                some(&new)
            ));
        }
        if !fixed.is_empty() {
            self.notes.push(format!(
                "These charts draw only some cells of a pivot, and keep to them when it grows: {}.",
                some(&fixed)
            ));
        }
        if !left.is_empty() {
            self.notes.push(format!(
                "These PivotTables came as the values they showed: {}. Add pivots here to have them \
                 follow their data again.",
                some(&left)
            ));
        }
        self
    }
}

/// Has a chart draw the columns of a pivot by their names, so that it grows with it. Gives whether it
/// still draws cells of the pivot by their place.
fn follow(chart: &mut Chart, title: &str, all: &CellRange, name: &str, shown: &Look) -> bool {
    let Look { columns, groups, changes, .. } = shown;
    let mut is_left = false;
    // A series is found by its column, which can move, so its name is not read from a place.
    let header = |at: CellPos| {
        let was = changes.iter().find(|change| change.at == at).and_then(Change::text);
        let is_header = groups.start.row.checked_sub(1) == Some(at.row);
        let column = at.col.checked_sub(groups.start.col).filter(|_| is_header);
        was.or_else(|| columns.get(column? as usize)).cloned()
    };
    for own in chart.series.iter_mut().filter_map(|own| own.name.as_mut()) {
        let SeriesName::Cell { range, .. } = &*own else { continue };
        let at = range.trim_start_matches('=').parse::<SheetRange>();
        let at = at.ok().filter(|at| is_equal(&at.sheet, title));
        if let Some(name) = at.and_then(|at| header(at.range.start)) {
            *own = SeriesName::Text(name.trim().to_string());
        }
    }
    let series = chart.series.iter_mut().flat_map(|own| [Some(&mut own.values), own.x.as_mut()]);
    for text in series.flatten().chain(&mut chart.categories) {
        let own = text.trim_start_matches('=').parse::<SheetRange>();
        let own = own.ok().filter(|own| is_equal(&own.sheet, title) && own.range.overlaps(all));
        let Some(SheetRange { range, .. }) = own else { continue };
        let rows = (range.start.row, range.end.row) == (groups.start.row, groups.end.row);
        let column = range.start.col.checked_sub(groups.start.col);
        let column = column.filter(|_| rows && range.start.col == range.end.col);
        match column.and_then(|at| columns.get(at as usize)) {
            Some(column) => *text = format!("{name}[{}]", escaped_column(column)),
            None => is_left = true,
        }
    }
    is_left
}

/// A pivot that was made.
struct Flow {
    reads: RangeRef,
    /// All that it may fill once it has more groups.
    fills: Vec<RangeRef>,
}

/// Whether what stands in one of `starts` can change `from`, through formulas and the pivots there are.
fn reaches(
    graph: &Graph,
    steps: &Steps,
    flows: &[Flow],
    starts: &[RangeRef],
    from: RangeRef,
) -> bool {
    let meets = |a: &RangeRef, b: &RangeRef| a.sheet == b.sheet && a.range.overlaps(&b.range);
    let mut seen: HashSet<CellRef> = HashSet::new();
    let mut passed: HashSet<usize> = HashSet::new();
    let (mut ranges, mut cells) = (starts.to_vec(), Vec::<CellRef>::new());
    loop {
        let (range, after) = if let Some(range) = ranges.pop() {
            (range, graph.readers(range))
        } else if let Some(at) = cells.pop() {
            (RangeRef { sheet: at.sheet, range: CellRange::cell(at.cell) }, steps.after(at))
        } else {
            return false;
        };
        if meets(&range, &from) {
            return true;
        }
        for (i, flow) in flows.iter().enumerate() {
            if meets(&range, &flow.reads) && passed.insert(i) {
                ranges.extend(&flow.fills);
            }
        }
        cells.extend(after.into_iter().filter(|at| seen.insert(*at)));
    }
}

/// Whether formulas read a label that would read differently here. A total or an empty cell matters to
/// all that read it, and one header for another to all but sums and the like, which pass over texts.
fn is_missed(graph: &Graph, sheet: u32, changes: &[Change]) -> bool {
    changes.iter().any(|change| {
        let at = RangeRef { sheet, range: CellRange::cell(change.at) };
        let mut readers = graph.readers(at).into_iter().filter_map(|own| graph.formula(own));
        readers.any(|own| {
            let is_alone = || own.reads.iter().any(|read| read.range == at);
            !change.is_label || is_alone() || !passes_over_texts(&own.text)
        })
    })
}

/// Whether a formula only adds up, averages or counts what it reads, whatever the texts there say.
fn passes_over_texts(formula: &str) -> bool {
    const CALLS: [&str; 8] =
        ["SUM", "AVERAGE", "MIN", "MAX", "COUNT", "COUNTA", "PRODUCT", "SUBTOTAL"];
    let Ok(expr) = parse::parse(formula) else { return false };
    let mut is_so = !matches!(expr.kind, Kind::Area(_));
    expr.each(&mut |part| {
        is_so &= match &part.kind {
            Kind::Call { name, .. } => CALLS.contains(&name.as_str()),
            Kind::Binary(way, ..) => matches!(
                way,
                parse::Op::Range
                    | parse::Op::Plus
                    | parse::Op::Minus
                    | parse::Op::Times
                    | parse::Op::Divide
            ),
            Kind::Number(_) | Kind::Missing | Kind::Area(_) => true,
            Kind::Negative(_) | Kind::Positive(_) | Kind::Percent(_) => true,
            _ => false,
        }
    });
    is_so
}

/// A conditional format or a data validation.
struct Rule<'a> {
    range: CellRange,
    /// The formulas in it, as they read in its first cell.
    formulas: Vec<String>,
    /// What a conditional format looks at.
    look: Option<&'a ConditionalRule>,
}

fn rules(sheet: &Sheet) -> Vec<Rule<'_>> {
    let formulas = |rule: serde_json::Value| -> Vec<String> {
        let texts = rule.as_object().into_iter().flatten();
        let formulas = texts.filter_map(|(key, own)| {
            let own = own.as_str()?;
            match key.as_str() {
                "source" if !own.starts_with('=') => Some(format!("={own}")),
                _ => own.starts_with('=').then(|| own.to_string()),
            }
        });
        formulas.collect()
    };
    let conditional = sheet.settings.conditional.iter().filter_map(Item::known).map(|own| {
        let formulas = formulas(serde_json::json!(own.rule));
        Rule { range: own.range, formulas, look: Some(&own.rule) }
    });
    let validation = sheet.settings.validation.iter().filter_map(Item::known).map(|own| {
        let formulas = formulas(serde_json::json!(own.rule));
        Rule { range: own.range, formulas, look: None }
    });
    conditional.chain(validation).collect()
}

/// Whether conditional formats or data validation read a cell that would show something else.
fn is_ruled(graph: &Graph, book: &Book, sheet: u32, changes: &[Change]) -> bool {
    (0..).zip(&book.workbook.sheets).any(|(index, own)| {
        let Some(own) = book.sheets.get(&own.id) else { return false };
        rules(own).into_iter().any(|Rule { range, formulas, look }| {
            // One that holds the cells themselves against a number is not told apart by their texts.
            let is_number = |own: &Operand| matches!(own, Operand::Number(_));
            let for_texts = match look {
                None | Some(ConditionalRule::Formula { .. }) => None,
                Some(ConditionalRule::Cell { when, .. }) => Some(
                    !is_number(&when.value) || when.to.as_ref().is_some_and(|to| !is_number(to)),
                ),
                Some(_) => Some(false),
            };
            if let Some(for_texts) = for_texts.filter(|_| index == sheet) {
                let mut own = changes.iter().filter(|change| range.contains(change.at));
                if own.any(|change| for_texts || change.text().is_none()) {
                    return true;
                }
            }
            formulas.iter().any(|text| {
                // What it reads from its first to its last cell.
                let read = |cell: CellPos| {
                    let rows = i64::from(cell.row) - i64::from(range.start.row);
                    let cols = i64::from(cell.col) - i64::from(range.start.col);
                    graph.read(&shift(text, rows, cols), CellRef { sheet: index, cell })
                };
                let (first, last) = (read(range.start), read(range.end));
                // One that finds its cells as it runs can read anything, and so can one that runs over
                // the edge of the sheet by its last cell.
                if first.reads.len() != last.reads.len() || first.dynamic {
                    return true;
                }
                first.reads.iter().zip(&last.reads).any(|(a, b)| {
                    let (first, last) = (a.range.range, b.range.range);
                    let start = CellPos::new(
                        first.start.row.min(last.start.row),
                        first.start.col.min(last.start.col),
                    );
                    let end = CellPos::new(
                        first.end.row.max(last.end.row),
                        first.end.col.max(last.end.col),
                    );
                    let all = CellRange { start, end };
                    a.range.sheet == sheet && changes.iter().any(|change| all.contains(change.at))
                })
            })
        })
    })
}

/// Whether a table, a name, a pivot or a linked source has the name.
fn is_taken(book: &Book, name: &str) -> bool {
    let names = book.workbook.names.iter().map(|own| &own.name);
    let names = names.chain(book.tables.values().map(|own| &own.name));
    let mut names = names.chain(book.pivots.values().map(|own| &own.name));
    names.any(|own| is_equal(own, name))
}

/// Whether names are one, as Excel sees them.
fn is_equal(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// A name like this one that nothing in the workbook has.
fn free_name(values: &Values, name: &str, other: &str, not: Option<&str>) -> String {
    let own = if is_name(name) { name.to_string() } else { spelled(name) };
    let own = if is_name(&own) { own } else { other.to_string() };
    let numbered = (2..).map(|n| format!("{own}_{n}"));
    let mut all = std::iter::once(own.clone()).chain(numbered);
    let is_free = |own: &String| {
        !is_taken(&values.import.book, own)
            && !values.lost.contains(&own.to_lowercase())
            && !not.is_some_and(|other| is_equal(other, own))
    };
    all.find(is_free).expect("numbers never run out")
}

impl Found {
    /// The pivot that shows what the file shows.
    fn ready(&self, values: &mut Values) -> Result<Ready, Why> {
        let asked = self.asked.as_ref().map_err(|why| *why)?;
        let book = &values.import.book;
        let sheet = book.sheets.get(&self.sheet).ok_or(UNREAD)?;
        let title = book.sheet_name(&self.sheet).to_string();
        if sheet.settings.merges.iter().any(|own| own.overlaps(&self.range)) {
            return Err("some of its cells are merged");
        }
        let on_it = |own: &Table| {
            let own = own.range.parse::<SheetRange>();
            own.is_ok_and(|own| own.sheet == title && own.range.overlaps(&self.range))
        };
        if book.tables.values().any(on_it) {
            return Err("a table stands in its cells");
        }
        values.know(&self.sheet);
        let mut cells = values.sheets[&self.sheet].range(self.range.start..=self.range.end);
        if cells
            .any(|(at, own)| self.range.contains(*at) && matches!(own.content, Content::Formula(_)))
        {
            return Err("a formula stands in its cells");
        }
        let from = source(&asked.source, values)?;
        if from.sheet == self.sheet && from.range.overlaps(&self.range) {
            return Err("its data stands in its cells");
        }
        let columns = &from.table.columns;
        let column = |at: usize| -> Result<String, Why> {
            let (own, was) = (columns.get(at), asked.columns.get(at));
            let own =
                own.filter(|own| was.is_some_and(|was| was.to_lowercase() == own.to_lowercase()));
            own.cloned().ok_or("the columns of its data have changed since it was refreshed")
        };
        let field = |own: &Field| {
            let column = column(own.column)?;
            let label = own.label.clone().filter(|label| *label != column);
            Ok(PivotField { column, by: None, label, other: Default::default() })
        };

        let start = CellPos::new(asked.header, self.range.start.col);
        let labels = asked.rows.len() as u32;
        let mut rows = asked.rows.iter().map(field).collect::<Result<Vec<_>, _>>()?;
        if let ([only], Some(own)) = (&mut rows[..], &asked.caption)
            && *own != only.column
            && values.at(&self.sheet, start) == CellValue::Text(own.clone())
        {
            only.label = Some(own.clone());
        }
        let headers = rows.iter().map(|own| own.label.as_ref().unwrap_or(&own.column).clone());
        let mut headers: Vec<String> = headers.collect();
        let mut shown = Vec::new();
        for (i, own) in (0..).zip(&asked.values) {
            let column = column(own.column)?;
            let usual = header(own.how, Some(&column));
            // As it looks in the cells, where it has the number format of the PivotTable. Empty ones can
            // be missing from the file.
            let first = start.col + labels + i;
            let last = if asked.across.is_some() { self.range.end.col } else { first };
            let from = CellPos::new(start.row + 1, first).min(self.range.end);
            let mut cells = values.sheets[&self.sheet].range(from..=self.range.end);
            let own_cell = cells.find(|(at, line)| {
                (first..=last).contains(&at.col) && line.content != Content::Blank
            });
            // Without a format it would get that of its data.
            let format = own_cell.map(|(_, line)| shown_as(line));
            // People put a space behind a name that a field has, since Excel wants another one.
            let trimmed = own.label.trim();
            let is_free = !headers.iter().any(|own| is_equal(own, trimmed));
            let label = if is_free { trimmed.to_string() } else { own.label.clone() };
            headers.push(label.clone());
            shown.push(PivotValue {
                column: Some(column),
                how: own.how,
                label: Some(label).filter(|own| !own.is_empty() && *own != usual),
                format,
                other: Default::default(),
            });
        }
        let mut filters = Vec::new();
        for own in &asked.filters {
            let column = column(own.column)?;
            let value = match (&own.cell, &own.values[..]) {
                (Some(at), [one]) if is_same(&values.at(&self.sheet, *at), &value_of(one)) => {
                    let cell = SheetRange { sheet: title.clone(), range: CellRange::cell(*at) };
                    FilterValue::Cell { cell: cell.to_string() }
                }
                (_, [one]) => FilterValue::One(one.clone()),
                (_, all) => FilterValue::List(all.to_vec()),
            };
            filters.push(PivotFilter {
                column,
                op: own.op,
                value,
                to: None,
                other: Default::default(),
            });
        }
        let sort = asked.sort.map(|(at, descending)| {
            let own = &shown[at];
            let by = own.label.clone().unwrap_or_else(|| header(own.how, own.column.as_deref()));
            PivotSort { by, descending, other: Default::default() }
        });
        let not = from.is_new.then_some(from.table.name.as_str());
        let pivot = Pivot {
            version: V1,
            name: free_name(values, &self.name, "Pivot", not),
            source: from.table.name.clone(),
            at: SheetRange { sheet: title, range: CellRange::cell(start) }.to_string(),
            rows,
            columns: asked.across.iter().map(field).collect::<Result<_, _>>()?,
            values: shown,
            filters,
            totals: asked.totals,
            sort,
            top: None,
            other: Default::default(),
        };
        let shown = self.look(&pivot, &from, start, values);
        let shown = shown.ok_or("its cells show something else than its data gives now")?;
        if !shown.is_alike {
            return Err("its groups have another number format than its data");
        }
        Ok(Ready { pivot, from, shown })
    }

    /// The cells that the pivot can fill as its data grows: all below it and, with groups in its columns,
    /// beside it, up to what is typed there. The live workbook has the same rule.
    fn room(&self, pivot: &Pivot, found: &[Found], values: &Values) -> Vec<CellRange> {
        let start = CellPos::new(self.header(), self.range.start.col);
        let wide = match pivot.columns.is_empty() {
            true => self.range.cols(),
            false => (MOST_COLUMNS + pivot.rows.len() + pivot.values.len()) as u32,
        };
        let last = start.col.saturating_add(wide - 1).min(MAX_COLS);
        let all = CellRange { start, end: CellPos::new(MAX_ROWS, last) };
        // Another PivotTable may become a pivot as well, and then only its first cell is in the way.
        let others: Vec<&Found> = found.iter().filter(|own| own.sheet == self.sheet).collect();
        let is_free = |at: CellPos| others.iter().any(|own| own.range.contains(at));
        let cells = values.sheets.get(&self.sheet).into_iter().flat_map(|own| own.range(start..));
        let typed = cells.filter(|(at, own)| own.content != Content::Blank && !is_free(**at));
        let starts = others.iter().map(|own| CellPos::new(own.header(), own.range.start.col));
        let mut stops: Vec<CellPos> = typed.map(|(at, _)| *at).chain(starts).collect();
        stops.retain(|at| *at != start && all.contains(*at));
        stops.sort_unstable();
        let (mut out, mut from, mut end) = (Vec::new(), start.row, last);
        for stop in stops {
            if stop.col > end {
                continue;
            }
            if stop.row > from {
                let end = CellPos::new(stop.row - 1, end);
                out.push(CellRange { start: CellPos::new(from, start.col), end });
                from = stop.row;
            }
            if stop.col == start.col {
                return out;
            }
            end = stop.col - 1;
        }
        let end = CellPos::new(MAX_ROWS, end);
        out.push(CellRange { start: CellPos::new(from, start.col), end });
        out
    }

    /// The row of its headers.
    fn header(&self) -> u32 {
        self.asked.as_ref().map_or(self.range.start.row, |own| own.header)
    }

    /// How the pivot looks in its place, or none when it gives other groups or numbers.
    fn look(&self, pivot: &Pivot, from: &From, start: CellPos, values: &Values) -> Option<Look> {
        let (grid, keys) = worked_out(pivot, from, values)?;
        let tall = self.range.end.row.checked_sub(start.row)?;
        // One without groups has an empty row here.
        if grid.rows.len() <= usize::from(grid.totals) {
            return None;
        }
        if (tall as usize, self.range.cols() as usize) != (grid.rows.len(), grid.columns.len()) {
            return None;
        }
        let place =
            |row: usize, col: usize| CellPos::new(start.row + row as u32, start.col + col as u32);
        let shown = |at: CellPos| values.at(&self.sheet, at);
        let mut changes = Vec::new();
        // What Excel has above the headers goes away.
        let above = (self.range.start.row..start.row).flat_map(|row| {
            (start.col..=self.range.end.col).map(move |col| CellPos::new(row, col))
        });
        let above = above.filter(|at| shown(*at) != CellValue::Blank);
        changes.extend(above.map(|at| Change::new(at, &shown(at), false)));

        let labels = grid.labels;
        let mut is_alike = true;
        for (col, here) in grid.columns.iter().enumerate() {
            let there = shown(place(0, col));
            let is_text = matches!(&there, CellValue::Text(own) if own == here);
            // An export has the groups as texts, as every header here is one.
            let key = col.checked_sub(labels).and_then(|at| keys.columns.get(at));
            let key = key.filter(|_| !pivot.columns.is_empty());
            if let Some(key) = key
                && !is_text
                && !is_group(key.first().unwrap_or(&CellValue::Blank), &there)
            {
                return None;
            }
            // The headers here are texts: days as `2026-05-01`, and other numbers without a format.
            if let (Some(_), CellValue::Number(n)) = (key, &there) {
                let line = values.line(&self.sheet, place(0, col));
                is_alike &= match line.map(shown_as).as_deref() {
                    Some("date" | "datetime") => *here != n.to_string(),
                    None | Some("general" | "year") => *here == n.to_string(),
                    _ => false,
                };
            }
            if !is_text {
                let is_total = key.is_none() && col >= labels && !pivot.columns.is_empty();
                changes.push(Change::new(place(0, col), &there, !is_total));
            }
        }

        let last = grid.rows.len().saturating_sub(1);
        for (row, own) in grid.rows.iter().enumerate() {
            for (col, here) in own.iter().enumerate() {
                let at = place(row + 1, col);
                let there = shown(at);
                let is_fine = if col < labels {
                    // A group that goes on is named only once in Excel.
                    let goes_on = || row > 0 && own[..=col] == grid.rows[row - 1][..=col];
                    grid.totals && row == last
                        || is_group(here, &there)
                        || there == CellValue::Blank && goes_on()
                } else {
                    let own = if pivot.columns.is_empty() { col - labels } else { 0 };
                    let how = pivot.values[own].how;
                    let counts =
                        matches!(how, Aggregate::Sum | Aggregate::Count | Aggregate::Share);
                    // Excel leaves a sum over nothing empty, and here it is zero.
                    let is_nothing = there == CellValue::Blank && *here == CellValue::Number(0.0);
                    is_same(&there, here) || counts && is_nothing
                };
                if !is_fine {
                    return None;
                }
                if col < labels && matches!(there, CellValue::Number(_)) {
                    let format = grid.formats[col].as_deref().unwrap_or("general");
                    let line = values.line(&self.sheet, at);
                    is_alike &= line.is_none_or(|line| shown_as(line) == format);
                }
                if !is_same(&there, here) {
                    changes.push(Change::new(at, &there, false));
                }
            }
        }
        let last = grid.rows.len() - usize::from(grid.totals);
        let groups = CellRange { start: place(1, 0), end: place(last, grid.columns.len() - 1) };
        Some(Look { changes, columns: grid.columns, is_alike, groups })
    }
}

/// The number format of a cell. Dates in the usual one have no name for it.
fn shown_as(line: &CellLine) -> String {
    let usual = match &line.content {
        Content::Date(date) if date.has_time() => "datetime",
        Content::Date(_) => "date",
        _ => "general",
    };
    line.format.clone().unwrap_or_else(|| usual.to_string())
}

fn value_of(input: &InputValue) -> CellValue {
    match input {
        InputValue::Text(text) => CellValue::Text(text.to_string()),
        InputValue::Number(n) => CellValue::Number(*n),
        InputValue::Bool(is) => CellValue::Bool(*is),
        InputValue::Date { date, .. } => CellValue::Number(date.serial()),
    }
}

/// Whether a cell names a group.
fn is_group(group: &CellValue, cell: &CellValue) -> bool {
    match (group, cell) {
        (CellValue::Blank, CellValue::Text(text)) => text == BLANK,
        (CellValue::Text(a), CellValue::Text(b)) => a.to_lowercase() == b.to_lowercase(),
        _ => is_same(cell, group),
    }
}

/// What the pivot gives with the values of the file.
fn worked_out(pivot: &Pivot, from: &From, values: &Values) -> Option<(Grid, Keys)> {
    let start = from.range.start;
    let known = (start.col..).zip(&from.table.columns).map(|(col, name)| {
        let line = values.line(&from.sheet, CellPos::new(start.row + 1, col));
        let format = line.map(shown_as).filter(|own| own != "general");
        Known { name: name.clone(), kind: None, format }
    });
    let known: Vec<Known> = known.collect();
    let cell = |text: &str| {
        let at: SheetRange = text.parse().map_err(|_| String::new())?;
        let mut sheets = values.import.book.workbook.sheets.iter();
        let own = sheets.find(|own| values.import.book.sheet_name(&own.id) == at.sheet);
        own.map(|own| values.at(&own.id, at.range.start)).ok_or_else(String::new)
    };
    let plan = plan(pivot, &known, &cell).ok()?;
    let place = |name: &String| from.table.columns.iter().position(|own| own == name);
    let columns: Vec<usize> = plan.reads.iter().map(place).collect::<Option<_>>()?;
    let mut tally = Tally::new(plan);
    for row in start.row + 1..=from.range.end.row - u32::from(from.table.totals) {
        let at = |col: &usize| values.at(&from.sheet, CellPos::new(row, start.col + *col as u32));
        let own: Vec<CellValue> = columns.iter().map(at).collect();
        if !tally.row(&own.iter().map(Datum::from).collect::<Vec<_>>()) {
            break;
        }
    }
    tally.finish_with_keys().ok()
}

/// The table that a PivotTable reads. Cells that are none yet become one.
fn source(source: &Source, values: &mut Values) -> Result<From, Why> {
    const GONE: Why = "its data is not a table or cells of the file";
    let book = &values.import.book;
    let id = |title: &str| {
        let mut all = book.workbook.sheets.iter();
        let own = all.find(|own| is_equal(book.sheet_name(&own.id), title));
        own.map(|own| own.id.clone())
    };
    let tables = || {
        book.tables.values().filter_map(|own| Some((own, own.range.parse::<SheetRange>().ok()?)))
    };
    let known = |(table, at): (&Table, SheetRange)| {
        let sheet = id(&at.sheet).ok_or(GONE)?;
        Ok(From { sheet, table: table.clone(), range: at.range, is_new: false })
    };
    let at = match source {
        Source::Named(name, local) => {
            if let Some(own) = tables().find(|(own, _)| is_equal(&own.name, name)) {
                let own = known(own)?;
                values.know(&own.sheet);
                return Ok(own);
            }
            let local = local.as_deref().and_then(id);
            let all = book.workbook.names.iter().filter(|own| is_equal(&own.name, name));
            let all: Vec<_> = all.collect();
            let own = all.iter().find(|own| own.sheet == local);
            // The file does not say whose name it is when only one can be meant.
            let own = own.or(all.first().filter(|_| all.len() == 1)).ok_or(GONE)?;
            own.refers_to.trim_start_matches('=').parse::<SheetRange>().map_err(|_| GONE)?
        }
        Source::Range(at) => at.clone(),
    };
    let sheet = id(&at.sheet).ok_or(GONE)?;
    let title = book.sheet_name(&sheet).to_string();
    values.know(&sheet);
    // Whole columns end with what is in them.
    let mut range = at.range;
    let cells = values.sheets[&sheet].range(range.start..=range.end);
    let used = cells.filter(|(at, own)| range.contains(**at) && own.content != Content::Blank);
    let last = used.map(|(at, _)| at.row).max().unwrap_or(0);
    range.end.row = range.end.row.min(last);
    let is_it = |own: &SheetRange| {
        is_equal(&own.sheet, &title) && (own.range == range || own.range == at.range)
    };
    if let Some(own) = tables().find(|(_, own)| is_it(own)) {
        return known(own);
    }
    if range.end.row <= range.start.row {
        return Err("its data has no rows");
    }
    let settings = &book.sheets[&sheet].settings;
    let mut arrays = values.import.arrays.get(&sheet).into_iter().flatten();
    if tables().any(|(_, own)| is_equal(&own.sheet, &title) && own.range.overlaps(&range))
        || settings.merges.iter().any(|own| own.overlaps(&range))
        || arrays.any(|own| own.overlaps(&range))
    {
        return Err(
            "its data cannot become a table, because of another table, merged cells or a formula \
             that fills several cells",
        );
    }
    let mut columns = Vec::new();
    let mut taken = HashSet::new();
    for col in range.start.col..=range.end.col {
        let own = values.line(&sheet, CellPos::new(range.start.row, col)).map(|own| &own.content);
        match own {
            Some(Content::Text(text))
                if !text.trim().is_empty() && taken.insert(text.to_lowercase()) =>
            {
                columns.push(text.to_string());
            }
            _ => return Err("its data has a column without a name of its own"),
        }
    }
    let table = Table {
        version: V1,
        name: free_name(values, &title, "Data", None),
        range: SheetRange { sheet: title, range }.to_string(),
        columns,
        totals: false,
        banded: Some(false),
        filters: Vec::new(),
        other: Default::default(),
    };
    Ok(From { sheet, table, range, is_new: true })
}
