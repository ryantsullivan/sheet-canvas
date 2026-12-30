//! A chart made from selected cells: which of them are names, which are numbers, and where it goes.

use std::collections::BTreeMap;
use std::ops::Range;

use serde_json::{Value, json};
use sheet_model::address::{MAX_COLS, MAX_ROWS};
use sheet_model::cells::Content;
use sheet_model::files::{ChartKind, Place};
use sheet_model::formula::escaped_column;
use sheet_model::numfmt::NumberFormat;
use sheet_model::reference::SheetRange;
use sheet_model::spark::{Spark, SparkKind};
use sheet_model::style::Role;
use sheet_model::{CellPos, CellRange, CellValue};

use crate::chart;
use crate::session::{Refused, Session, Table};
use crate::show;
use crate::target::Target;

/// The most cells that are looked at. A chart of more says nothing anyway.
const MOST: u64 = 200_000;
/// The rows of headings and names that are looked for above the numbers.
const MOST_HEADINGS: usize = 10;

#[derive(Clone, Copy, PartialEq)]
enum Is {
    Blank,
    Words,
    Date,
    Number(f64),
    /// A formula that went wrong, where a number or a name should be.
    Wrong,
}

impl Is {
    /// Whether it counts as a number among others.
    fn measures(self) -> bool {
        matches!(self, Self::Number(_) | Self::Wrong)
    }

    fn is_year(self) -> bool {
        matches!(self, Self::Number(n) if n.fract() == 0.0 && (1900.0..=2200.0).contains(&n))
    }
}

/// A sheet, of which only the cells in some blocks count. Without any, all of them do.
#[derive(Clone, Copy)]
struct On<'a> {
    sheet: &'a str,
    parts: &'a [CellRange],
}

/// A block of cells, read along its columns or, turned, along its rows.
struct Block<'a> {
    session: &'a Session,
    sheet: On<'a>,
    range: CellRange,
    turned: bool,
}

impl Block<'_> {
    fn pos(&self, line: u32, step: u32) -> CellPos {
        let (down, right) = if self.turned { (line, step) } else { (step, line) };
        CellPos::new(self.range.start.row + down, self.range.start.col + right)
    }

    fn lines(&self) -> u32 {
        let (rows, cols) = size(self.range);
        if self.turned { rows } else { cols }
    }

    fn steps(&self) -> u32 {
        let (rows, cols) = size(self.range);
        if self.turned { cols } else { rows }
    }

    fn is(&self, line: u32, step: u32) -> Is {
        is(self.session, self.sheet, self.pos(line, step))
    }

    fn address(&self, line: u32, steps: (u32, u32)) -> String {
        let range = CellRange::new(self.pos(line, steps.0), self.pos(line, steps.1));
        self.session.address(self.sheet.sheet, range)
    }

    /// Whether a step is a total of the others: all its numbers are, or its table says so.
    fn is_total(&self, step: u32, lines_from: u32) -> bool {
        let at = self.pos(lines_from, step);
        let in_table = |table: &Table| {
            let Target { sheet, range } = &table.at;
            table.totals
                && sheet == self.sheet.sheet
                && range.contains(at)
                && range.end.row == at.row
        };
        !self.turned && self.session.named_tables().iter().any(in_table)
            || self.all_totals((lines_from..self.lines()).map(|line| self.pos(line, step)))
    }

    /// Whether a line adds up the others.
    fn adds_up(&self, line: u32, from: u32) -> bool {
        Block { turned: !self.turned, ..*self }.is_total(line, from)
    }

    /// Whether there are numbers in these cells, all of them with the look of a total.
    fn all_totals(&self, cells: impl Iterator<Item = CellPos>) -> bool {
        let is_number = |pos: &CellPos| is(self.session, self.sheet, *pos).measures();
        let mut numbers = cells.filter(is_number).peekable();
        let lines = self.session.cells(self.sheet.sheet);
        let total = |pos| lines.get(&pos).is_some_and(|cell| cell.role == Some(Role::Total));
        numbers.peek().is_some() && numbers.all(total)
    }

    /// The numbers of a line: a column of a pivot or a linked source by its name, as it gets more and
    /// fewer rows, and other cells by their address.
    fn values(&self, line: u32, (from, to): (u32, u32)) -> String {
        let (first, last) = (self.pos(line, from), self.pos(line, to));
        let block = self.session.blocks().iter().find(|block| {
            let range = block.at.range;
            let end = range.end.row - u32::from(block.totals);
            block.at.sheet == self.sheet.sheet
                && !self.turned
                && range.contains(first)
                && (first.row, last.row) == (range.start.row + 1, end)
        });
        let named = block.and_then(|block| {
            let column = block.columns.get((first.col - block.at.range.start.col) as usize)?;
            Some(format!("{}[{}]", block.name, escaped_column(column)))
        });
        named.unwrap_or_else(|| self.address(line, (from, to)))
    }
}

/// Whether these are names of what is beside or below them, which is `others`: words, days, or years.
fn names(all: impl Iterator<Item = Is>, others: impl Iterator<Item = Is>) -> bool {
    let (mut some, mut numbers) = (false, Vec::new());
    for is in all {
        some |= !matches!(is, Is::Blank | Is::Wrong);
        if let Is::Number(n) = is {
            if !is.is_year() {
                return false;
            }
            numbers.push(n);
        }
    }
    let one_by_one = numbers.windows(2).all(|pair| pair[1] == pair[0] + 1.0);
    let in_order = numbers.windows(2).all(|pair| pair[0] < pair[1])
        || numbers.windows(2).all(|pair| pair[0] > pair[1]);
    // Numbers that could be years are so for sure when the others could not.
    let mut others = others.filter(|is| matches!(is, Is::Number(_)));
    let are_years = numbers.len() > 1 && one_by_one || in_order && others.any(|is| !is.is_year());
    some && (numbers.is_empty() || are_years)
}

/// A chart over some blocks of cells, as its id and its file. `charts` are those there are, by their ids.
pub(crate) fn over(
    session: &Session,
    sheet: &str,
    parts: &[CellRange],
    kind: ChartKind,
    charts: &BTreeMap<String, Value>,
) -> Result<(String, Value), Refused> {
    along(session, sheet, parts, kind, charts, None)
}

/// The same, where `turned` says whether each row is a series, or each column. Without it, the cells do.
pub(crate) fn along(
    session: &Session,
    name: &str,
    parts: &[CellRange],
    kind: ChartKind,
    charts: &BTreeMap<String, Value>,
    turned: Option<bool>,
) -> Result<(String, Value), Refused> {
    let none = || Refused("There are no numbers in these cells to make a chart of.".into());
    let is_one = parts.len() == 1;
    let sheet = On { sheet: name, parts: if is_one { &[] } else { parts } };
    let range = parts.iter().copied().reduce(join).ok_or_else(none)?;
    let used = session.used(name).and_then(|used| meet(range, used)).ok_or_else(none)?;
    let range = if range.start == range.end { around(session, sheet, used) } else { used };
    let (rows, cols) = size(range);
    if u64::from(rows) * u64::from(cols) > MOST {
        return Err(Refused("These are too many cells for a chart. Select fewer.".into()));
    }
    let mut range = trim(session, sheet, range).ok_or_else(none)?;
    if is_one && size(range) == (1, 1) {
        // A merged cell, or one with blank ones, stands for the cells around it too.
        range = trim(session, sheet, around(session, sheet, range)).ok_or_else(none)?;
    }
    // What stands above a blank row is a heading when names stand below that row as well.
    let row = |row: u32| {
        (range.start.col..=range.end.col).map(move |c| is(session, sheet, CellPos::new(row, c)))
    };
    let has_words = |at: u32| {
        row(at).any(|is| is == Is::Words) && !row(at).any(|is| matches!(is, Is::Number(_)))
    };
    let blank = (range.start.row + 1..range.end.row)
        .take(MOST_HEADINGS)
        .take_while(|at| has_words(at - 1) || row(at - 1).all(|is| is == Is::Blank))
        .filter(|at| row(*at).all(|is| is == Is::Blank) && has_words(at + 1))
        .last();
    if let Some(blank) = blank {
        range.start.row = blank + 1;
        range = trim(session, sheet, range).ok_or_else(none)?;
    }
    // A heading over the cells, and what is blank below it, is no part of them.
    if size(range).1 > 1 {
        let part = |row: u32| {
            let cells = (range.start.col..=range.end.col).map(|col| CellPos::new(row, col));
            let mut filled = cells.filter(|pos| is(session, sheet, *pos) != Is::Blank);
            match (filled.next(), filled.next()) {
                (None, _) => false,
                (Some(only), None) => {
                    only.col > range.start.col || is(session, sheet, only) != Is::Words
                }
                _ => true,
            }
        };
        let first = (range.start.row..range.end.row).take(MOST_HEADINGS).find(|row| part(*row));
        range.start.row = first.unwrap_or(range.start.row);
        // The heading may have stood beside the rest of them.
        range = trim(session, sheet, range).ok_or_else(none)?;
    }

    // Names stand above, at the side, or both. Of some rows of them, the last one says the most.
    let mut block = Block { session, sheet, range, turned: false };
    let (rows, cols) = size(range);
    let side = u32::from(cols > 1);
    let cells = |cols: Range<u32>, rows: Range<u32>| {
        let block = &block;
        rows.flat_map(move |row| cols.clone().map(move |col| block.is(col, row)))
    };
    let above = |row: u32| names(cells(side..cols, row..row + 1), cells(side..cols, row + 1..rows));
    let mut row = 0;
    while row + 1 < rows && row < MOST_HEADINGS as u32 && above(row) {
        // Under a row that names every column, words are values that are not there.
        if row > 0
            && (cols == 1 || (block.is(0, row - 1) != Is::Blank && block.is(0, row) != Is::Blank))
        {
            break;
        }
        row += 1;
    }
    let mut column =
        u32::from(cols > 1 && names(cells(0..1, row..rows), cells(1..cols, row..rows)));
    // More columns of words follow. The first one has the names.
    let is_words = |col: &u32| {
        let of = || cells(*col..col + 1, row..rows);
        of().any(|is| is == Is::Words) && !of().any(|is| matches!(is, Is::Number(_) | Is::Date))
    };
    if column > 0 {
        column += (1..cols - 1).take_while(is_words).count() as u32;
    }

    // The shorter side has the series. Words among the numbers count on neither. A pivot has them in
    // its columns, which are read by name.
    let measured = |cols: Range<u32>, rows: Range<u32>| cells(cols, rows).any(Is::measures);
    let across = (column..cols).filter(|col| measured(*col..col + 1, row..rows)).count();
    let down = (row..rows).filter(|row| measured(column..cols, *row..row + 1)).count();
    let of_block = session.blocks().iter().find(|own| {
        own.at.sheet == name
            && own.at.range.contains(range.start)
            && own.at.range.contains(range.end)
    });
    let pivot = of_block.is_some_and(|own| own.id.starts_with("pivots/"));
    block.turned = turned.unwrap_or(across > down && of_block.is_none());
    let (lines_from, from) = if block.turned { (row, column) } else { (column, row) };
    // Where the names of the series and of what is along them are.
    let last = row.saturating_sub(1);
    let (own, along) = if block.turned { (0, last) } else { (last, 0) };
    let mut to = block.steps() - 1;
    let is_total = |step: u32| block.is_total(step, lines_from);
    let measures =
        |step: u32| (lines_from..block.lines()).any(|line| block.is(line, step).measures());
    let is_waterfall = kind == ChartKind::Waterfall;
    // A remark may stand below the totals. A waterfall leads from one of them to the next.
    while !is_waterfall && let Some(last) = (from..=to).rev().find(|step| measures(*step)) {
        if !is_total(last) || (from..last).filter(|step| measures(*step)).all(is_total) {
            break;
        }
        to = last - 1;
    }
    let of = |line: u32| {
        let block = &block;
        (from..=to).map(move |at| block.is(line, at))
    };
    let numbers = |line: &u32| of(*line).any(Is::measures);
    let mut lines: Vec<u32> = (lines_from..block.lines()).filter(numbers).collect();
    let mut leave_out = |out: &dyn Fn(u32) -> bool| {
        if lines.iter().any(|line| !out(*line)) {
            lines.retain(|line| !out(*line));
        }
    };
    leave_out(&|line| block.adds_up(line, from));
    // A pivot names the columns that add up its others so.
    leave_out(&|line| {
        let head = session.shown(name, block.pos(line, own)).text;
        pivot && (head == "Total" || head.starts_with("Total: "))
    });
    if kind != ChartKind::Scatter {
        // Years that are no names are no amounts either.
        leave_out(&|line| {
            let head = session.shown(name, block.pos(line, own)).text.to_lowercase();
            from > 0 && head.contains("year") && of(line).all(|is| is.is_year() || is == Is::Blank)
        });
    }
    // Days and years are names to most charts, and one direction of this one.
    let is_scale = |line: &u32| {
        numbers(line) && !of(*line).any(|is| matches!(is, Is::Words | Is::Date))
            || of(*line).any(|is| is == Is::Date)
                && of(*line).all(|is| matches!(is, Is::Date | Is::Blank))
    };
    if kind == ChartKind::Scatter
        && let Some(x) = (0..block.lines()).find(is_scale)
    {
        lines.retain(|line| *line != x);
        lines.insert(0, x);
    }
    let x = match kind {
        ChartKind::Scatter if lines.len() < 2 => {
            return Err(Refused(
                "A scatter chart needs two columns of numbers, one for each direction.".into(),
            ));
        }
        ChartKind::Scatter => Some(lines.remove(0)),
        _ => None,
    };
    if matches!(kind, ChartKind::Pie | ChartKind::Doughnut | ChartKind::Waterfall) {
        lines.truncate(1);
    }
    if lines.is_empty() {
        return Err(none());
    }
    // A series is one run of cells, so none may lie in it that were not selected.
    let is_other = |at: CellPos| {
        !sheet.parts.iter().any(|part| part.contains(at))
            && session.value(name, at) != CellValue::Blank
    };
    let names = (lines_from > 0 && x.is_none()).then_some(along);
    let drawn = lines.iter().copied().chain(x).chain(names);
    if !is_one && drawn.clone().any(|line| (from..=to).any(|at| is_other(block.pos(line, at)))) {
        return Err(Refused(
            "There are other cells between or below the selected ones, which the chart would show too. \
             Select blocks that have the same rows or the same columns."
                .into(),
        ));
    }
    let named = |line: u32| from > 0 && block.is(line, own) != Is::Blank;
    let mut series: Vec<Value> = Vec::new();
    for line in &lines {
        let mut one = json!({ "values": block.values(*line, (from, to)) });
        if named(*line) {
            one["name"] = json!({ "ref": block.address(*line, (own, own)) });
        }
        if let Some(x) = x {
            one["x"] = block.values(x, (from, to)).into();
        }
        series.push(one);
    }
    if kind == ChartKind::Combo && series.len() > 1 {
        let last = series.last_mut().expect("there are two");
        last["as"] = "line".into();
        // Beside amounts in thousands, a margin would lie flat on the bottom.
        let (line, others) = lines.split_last().expect("there are two");
        let sort = |line: u32| sort_of(session, name, (from..=to).map(|at| block.pos(line, at)));
        let own = sort(*line);
        if others.iter().map(|line| sort(*line)).all(|other| is_apart(own, other)) {
            last["axis"] = "secondary".into();
        }
    }

    let title = (lines.len() == 1 && named(lines[0]))
        .then(|| session.shown(name, block.pos(lines[0], own)).text);
    let mut file = json!({ "type": kind, "series": series, "place": { "cell": place(session, name, range, charts) } });
    if lines_from > 0 && x.is_none() {
        file["categories"] = block.values(along, (from, to)).into();
    }
    if let Some(title) = title {
        file["title"] = title.into();
    }
    show::new_chart(session, file, |id| charts.contains_key(id))
}

/// A small chart for each row of numbers in the cells beside them, or for a column in the cell below it.
pub(crate) fn sparks(
    session: &Session,
    sheet: &str,
    range: CellRange,
    kind: SparkKind,
) -> Result<Vec<(CellPos, Spark)>, Refused> {
    let none =
        || Refused("Select rows of numbers to draw, such as twelve months of each year.".into());
    let drawn = |turned: bool| -> Result<Vec<CellRange>, Refused> {
        let there = BTreeMap::new();
        let (_, file) = along(session, sheet, &[range], ChartKind::Line, &there, Some(turned))
            .map_err(|_| none())?;
        let series = file["series"].as_array().into_iter().flatten();
        let read = series.filter_map(|one| one["values"].as_str()?.parse::<SheetRange>().ok());
        Ok(read.map(|own| own.range).filter(|own| own.start != own.end).collect())
    };
    let rows = drawn(true)?;
    let (all, down) = if rows.is_empty() { (drawn(false)?, true) } else { (rows, false) };
    let whole = all.iter().copied().reduce(join).ok_or_else(none)?;
    let is_free = |at: &CellPos| {
        let line = session.cells(sheet).get(at);
        line.is_none_or(|line| line.content == Content::Blank)
            && session.value(sheet, *at) == CellValue::Blank
    };
    let places = |away: u32| -> Vec<CellPos> {
        let place = |own: &CellRange| match down {
            true => CellPos::new(whole.end.row + away, own.start.col),
            false => CellPos::new(own.start.row, whole.end.col + away),
        };
        all.iter().map(place).collect()
    };
    let ends = if down { MAX_ROWS - whole.end.row } else { MAX_COLS - whole.end.col };
    let free = (1..=ends).map(places).find(|places| places.iter().all(is_free));
    let free = free.ok_or_else(|| Refused("There is no room beside these cells.".into()))?;
    let spark = |own: &CellRange| Spark { kind, data: own.to_string(), ..Spark::default() };
    Ok(free.into_iter().zip(all.iter().map(spark)).collect())
}

/// Beside the cells, and off the corner of a chart that is there already.
fn place(
    session: &Session,
    sheet: &str,
    range: CellRange,
    charts: &BTreeMap<String, Value>,
) -> String {
    let places = charts.values().filter_map(|file| file.get("place")).cloned();
    let places = places.filter_map(|place| serde_json::from_value::<Place>(place).ok());
    let taken: Vec<CellPos> = places.filter(|at| at.sheet == sheet).map(|at| at.cell).collect();
    let mut at = CellPos::new(range.start.row, (range.end.col + 2).min(MAX_COLS));
    while taken.contains(&at) && at.row < MAX_ROWS {
        at = CellPos::new(at.row + 1, (at.col + 1).min(MAX_COLS));
    }
    session.address(sheet, CellRange::cell(at))
}

fn is(session: &Session, on: On, pos: CellPos) -> Is {
    let On { sheet, parts } = on;
    if !parts.is_empty() && !parts.iter().any(|part| part.contains(pos)) {
        return Is::Blank;
    }
    match session.value(sheet, pos) {
        CellValue::Blank => Is::Blank,
        CellValue::Text(text) if text.trim().is_empty() => Is::Blank,
        CellValue::Number(n) => {
            let code = chart::code_at(session, sheet, pos);
            let format = code.and_then(|code| NumberFormat::parse(&code).ok());
            if format.is_some_and(|f| f.is_day()) { Is::Date } else { Is::Number(n) }
        }
        CellValue::Error { .. } => Is::Wrong,
        _ => Is::Words,
    }
}

/// Whether numbers are shares, and the largest one of them.
pub(crate) fn sort_of(
    session: &Session,
    sheet: &str,
    cells: impl Iterator<Item = CellPos>,
) -> (bool, f64) {
    let (mut share, mut most) = (None, 0.0f64);
    for pos in cells {
        if let CellValue::Number(n) = session.value(sheet, pos) {
            share = share.or_else(|| {
                let code = chart::code_at(session, sheet, pos)?;
                Some(NumberFormat::parse(&code).is_ok_and(|format| format.is_percent()))
            });
            most = most.max(n.abs());
        }
    }
    (share.unwrap_or(false), most)
}

/// Whether two sorts of numbers cannot be read on one scale.
pub(crate) fn is_apart(a: (bool, f64), b: (bool, f64)) -> bool {
    let (small, large) = (a.1.min(b.1), a.1.max(b.1));
    a.0 != b.0 || small > 0.0 && large / small >= 20.0
}

fn size(range: CellRange) -> (u32, u32) {
    (range.end.row - range.start.row + 1, range.end.col - range.start.col + 1)
}

fn meet(a: CellRange, b: CellRange) -> Option<CellRange> {
    let start = CellPos::new(a.start.row.max(b.start.row), a.start.col.max(b.start.col));
    let end = CellPos::new(a.end.row.min(b.end.row), a.end.col.min(b.end.col));
    (start.row <= end.row && start.col <= end.col).then_some(CellRange { start, end })
}

fn holds(session: &Session, sheet: On, mut range: impl Iterator<Item = CellPos>) -> bool {
    range.any(|pos| is(session, sheet, pos) != Is::Blank)
}

/// The filled cells that a single one is part of, up to blank ones on every side.
fn around(session: &Session, sheet: On, cell: CellRange) -> CellRange {
    let Some(used) = session.used(sheet.sheet) else { return cell };
    let mut out = cell;
    let is_small = |range: CellRange| {
        let (rows, cols) = size(range);
        u64::from(rows) * u64::from(cols) <= MOST
    };
    loop {
        let before = out;
        let cols = out.start.col.saturating_sub(1).max(used.start.col)
            ..=(out.end.col + 1).min(used.end.col);
        let row =
            |row: u32| holds(session, sheet, cols.clone().map(move |col| CellPos::new(row, col)));
        // As far up and down as it goes, before the longer look at each side.
        while out.start.row > used.start.row && is_small(out) && row(out.start.row - 1) {
            out.start.row -= 1;
        }
        while out.end.row < used.end.row && is_small(out) && row(out.end.row + 1) {
            out.end.row += 1;
        }
        let rows = out.start.row.saturating_sub(1).max(used.start.row)
            ..=(out.end.row + 1).min(used.end.row);
        let col =
            |col: u32| holds(session, sheet, rows.clone().map(move |row| CellPos::new(row, col)));
        if out.start.col > used.start.col && col(out.start.col - 1) {
            out.start.col -= 1;
        }
        if out.end.col < used.end.col && col(out.end.col + 1) {
            out.end.col += 1;
        }
        if out == before || !is_small(out) {
            return out;
        }
    }
}

/// Without the blank rows and columns at its edges.
fn trim(session: &Session, sheet: On, range: CellRange) -> Option<CellRange> {
    let filled = range.cells().filter(|pos| is(session, sheet, *pos) != Is::Blank);
    filled.map(CellRange::cell).reduce(join)
}

/// The smallest range that has both in it.
pub(crate) fn join(a: CellRange, b: CellRange) -> CellRange {
    CellRange {
        start: CellPos::new(a.start.row.min(b.start.row), a.start.col.min(b.start.col)),
        end: CellPos::new(a.end.row.max(b.end.row), a.end.col.max(b.end.col)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::tests::{files, open};

    fn session(cells: &str) -> Session {
        let cells = format!("# sheet: Plan\n{cells}");
        open(&files(&[("plan", &cells)], json!({"version": 1, "sheets": [{"id": "plan"}]}))).1
    }

    #[test]
    fn small_charts_stand_beside_their_rows() {
        let made = |cells: &str, range: &str| {
            let session = session(cells);
            let made = sparks(&session, "plan", range.parse().unwrap(), SparkKind::Column);
            made.map_err(|why| why.0).map(|made| {
                let text = |(at, own): (CellPos, Spark)| format!("{at} {}", own.data);
                made.into_iter().map(text).collect::<Vec<_>>()
            })
        };
        let plan = "A1 \"Stand\"\nB1 \"Jan\"\nC1 \"Feb\"\nD1 \"Total\"  @total\nA2 \"Harbor\"\nB2 4\nC2 6\n\
            D2 =B2+C2  @total\nA3 \"Market\"\nB3 5\nC3 3\nD3 =B3+C3  @total\n";
        // The totals are no part of a row, and what is beside it stays.
        for range in ["A1:D3", "B2:C3", "C2"] {
            assert_eq!(made(plan, range).unwrap(), ["E2 B2:C2", "E3 B3:C3"], "{range}");
        }
        assert_eq!(made("A1 1\nA2 5\nA3 2\n", "A1:A3").unwrap(), ["A4 A1:A3"]);
        assert!(made("A1 \"Stand\"\n", "A1").unwrap_err().contains("rows of numbers"));
    }

    fn sketch(session: &Session, range: &str, kind: &str) -> Result<(String, Value), String> {
        let kind = serde_json::from_value(kind.into()).unwrap();
        let parts: Vec<_> = range.split(',').map(|one| one.parse().unwrap()).collect();
        over(session, "plan", &parts, kind, &BTreeMap::new()).map_err(|why| why.0)
    }

    const TRIPS: &str = "A1 \"Region\"\nB1 \"Revenue\"\nC1 \"Cost\"\nD1 \"Lead\"\n\
        A2 \"Harbour\"\nB2 5\nC2 3\nD2 \"Ann\"\nA3 \"Islands\"\nB3 6\nC3 4\nD3 \"Bo\"\n\
        A4 \"River\"\nB4 7\nC4 2\nD4 \"Cy\"\nA5 \"All\"  @total\nB5 =SUM(B2:B4)  @total\n\
        C5 =SUM(C2:C4)  @total\n";

    #[test]
    fn names_numbers_and_the_total_are_told_apart() {
        let session = session(TRIPS);
        let (id, file) = sketch(&session, "A1:D5", "column").unwrap();
        assert_eq!((id.as_str(), file.get("title")), ("chart", None));
        assert_eq!(file["categories"], "Plan!A2:A4");
        let one = |col: &str| json!({"name": {"ref": format!("Plan!{col}1")}, "values": format!("Plan!{col}2:{col}4")});
        assert_eq!(file["series"], json!([one("B"), one("C")]));
        assert_eq!(
            (&file["place"]["sheet"], &file["place"]["cell"]),
            (&json!("plan"), &json!("F1"))
        );

        // One cell stands for all of them, and so does more than there is.
        for range in ["B3", "A1:Z900"] {
            assert_eq!(sketch(&session, range, "column").unwrap().1, file, "{range}");
        }
        let (id, pie) = sketch(&session, "A1:C5", "pie").unwrap();
        assert_eq!((id.as_str(), &pie["title"]), ("revenue", &json!("Revenue")));
        assert_eq!(pie["series"], json!([one("B")]));
        let (_, scatter) = sketch(&session, "A1:C5", "scatter").unwrap();
        assert_eq!(scatter["series"][0]["x"], "Plan!B2:B4");
        assert_eq!(scatter["series"][0]["values"], "Plan!C2:C4");
        assert_eq!(scatter.get("categories"), None);
        let combo = sketch(&session, "A1:C5", "combo").unwrap().1;
        assert_eq!(
            (combo["series"][0].get("as"), &combo["series"][1]["as"]),
            (None, &json!("line"))
        );
    }

    #[test]
    fn a_waterfall_keeps_its_totals() {
        let session = session(
            "A1 \"Step\"\nB1 \"Profit\"\nA2 \"Sales\"\nB2 100\nA3 \"Costs\"\nB3 -70\n\
             A4 \"Left\"  @total\nB4 =SUM(B2:B3)  @total\nA5 \"Tax\"\nB5 -10\n\
             A6 \"Profit\"  @total\nB6 =B4+B5  @total\n",
        );
        let (_, file) = sketch(&session, "A1:B6", "waterfall").unwrap();
        assert_eq!((&file["categories"], &file["title"]), (&json!("Plan!A2:A6"), &json!("Profit")));
        let one = json!({"name": {"ref": "Plan!B1"}, "values": "Plan!B2:B6", "labels": true,
            "totals": ["Plan!B2", "Plan!B4", "Plan!B6"]});
        assert_eq!(file["series"], json!([one]));
    }

    #[test]
    fn blocks_that_stand_apart_make_one_chart() {
        let session = session(TRIPS);
        let (_, file) = sketch(&session, "A1:A5,C1:C5", "pie").unwrap();
        assert_eq!(file["categories"], "Plan!A2:A4");
        assert_eq!(file["series"], json!([{"name": {"ref": "Plan!C1"}, "values": "Plan!C2:C4"}]));
        let (_, rows) = sketch(&session, "A1:C1,A3:C3", "column").unwrap();
        assert_eq!(rows["categories"], "Plan!B1:C1");
        assert_eq!(rows["series"][0]["values"], "Plan!B3:C3");
        // A series is one run of cells, which would take in those that were left out.
        let gap = "A1 \"North\"\nB1 1\nA2 \"South\"\nB2 2\nA3 \"East\"\nB3 3\nA5 \"West\"\nB5 5\n";
        let session = self::session(gap);
        assert!(sketch(&session, "A1:B1,A3:B3", "column").is_err());
        assert!(sketch(&session, "A3:B3,A5:B5", "column").is_ok());
    }

    #[test]
    fn a_line_of_another_sort_has_its_own_scale() {
        let of = |cells: &str| {
            let session = session(cells);
            sketch(&session, "A1:B2", "combo").unwrap().1["series"][1].get("axis").cloned()
        };
        assert_eq!(
            of("A1 900\nB1 0.2  fmt:percent0\nA2 800\nB2 0.3  fmt:percent0\n"),
            Some("secondary".into())
        );
        assert_eq!(of("A1 900\nB1 4\nA2 800\nB2 5\n"), Some("secondary".into()));
        assert_eq!(of("A1 900\nB1 450\nA2 800\nB2 500\n"), None);
    }

    #[test]
    fn the_shorter_side_has_the_series_and_years_are_names() {
        let wide = "A1 \"Sales by year\"\nA2 \"Region\"\nB2 2026\nC2 2027\nD2 2028\n\
            A3 \"North\"\nB3 1\nC3 2\nD3 3\nA4 \"South\"\nB4 4\nC4 5\nD4 6\n";
        let session = session(wide);
        let file = sketch(&session, "A1:D4", "line").unwrap().1;
        assert_eq!(file["categories"], "Plan!B2:D2");
        assert_eq!(file["series"][1], json!({"name": {"ref": "Plan!A4"}, "values": "Plan!B4:D4"}));
        let plain = sketch(&session, "B3:C4", "bar").unwrap().1;
        assert_eq!(plain["series"], json!([{"values": "Plan!B3:B4"}, {"values": "Plan!C3:C4"}]));
    }

    #[test]
    fn headings_are_told_from_names() {
        let table = |top: &str, at: u32| {
            let rows = (0..3).map(|i| format!("A{0} \"Region {i}\"\nB{0} {i}\nC{0} 9\n", at + i));
            session(&format!("{top}{}", rows.collect::<String>()))
        };
        let names = "A3 \"Region\"\nB3 \"Revenue\"\nC3 \"Cost\"\n";
        let blank = table(&format!("A1 \"Sales by region\"\n{names}"), 4);
        let file = sketch(&blank, "A1:C6", "column").unwrap().1;
        assert_eq!(file["categories"], "Plan!A4:A6");
        assert_eq!(file["series"][0], json!({"name": {"ref": "Plan!B3"}, "values": "Plan!B4:B6"}));

        let above = table(&format!("A1 \"Sales\"\nB2 \"This year\"\nC2 \"Last year\"\n{names}"), 4);
        let same = sketch(&above, "A1:C6", "column").unwrap().1;
        assert_eq!((&same["categories"], &same["series"]), (&file["categories"], &file["series"]));

        let one = session("B1 \"Sales\"\nA2 \"North\"\nB2 1\nA3 \"South\"\nB3 2\n");
        let (id, file) = sketch(&one, "A1:B3", "column").unwrap();
        assert_eq!((id.as_str(), &file["title"]), ("sales", &json!("Sales")));

        // A blank first cell alone says nothing about the numbers beside it.
        let bare = session("C2 5\nB3 6\nC3 7\nB4 8\nC4 9\n");
        let file = sketch(&bare, "B2:C4", "column").unwrap().1;
        assert_eq!(file["series"], json!([{"values": "Plan!B2:B4"}, {"values": "Plan!C2:C4"}]));
    }

    #[test]
    fn words_among_the_columns_make_no_series() {
        let people = session(
            "A1 \"Region\"\nB1 \"Owner\"\nC1 \"Country\"\nD1 \"Sales\"\n\
             A2 \"North\"\nB2 \"Ann\"\nC2 \"NL\"\nD2 5\nA3 \"South\"\nB3 \"Bo\"\nC3 \"FR\"\nD3 6\n",
        );
        let file = sketch(&people, "A1:D3", "column").unwrap().1;
        assert_eq!(file["categories"], "Plan!A2:A3");
        assert_eq!(file["series"], json!([{"name": {"ref": "Plan!D1"}, "values": "Plan!D2:D3"}]));

        let wide = session(
            "A1 \"Region\"\nB1 \"Owner\"\nC1 \"Q1\"\nD1 \"Q2\"\nE1 \"Q3\"\n\
             A2 \"North\"\nB2 \"Ann\"\nC2 1\nD2 2\nE2 3\nA3 \"South\"\nB3 \"Bo\"\nC3 4\nD3 5\nE3 6\n",
        );
        let file = sketch(&wide, "A1:E3", "line").unwrap().1;
        assert_eq!(file["categories"], "Plan!C1:E1");
        assert_eq!(file["series"][0], json!({"name": {"ref": "Plan!A2"}, "values": "Plan!C2:E2"}));

        let beside = session(
            "A1 \"Sales\"\nB3 \"Region\"\nC3 \"Revenue\"\nB4 \"North\"\nC4 5\nB5 \"South\"\nC5 6\n",
        );
        let file = sketch(&beside, "A1:C5", "column").unwrap().1;
        assert_eq!(file["categories"], "Plan!B4:B5");
        assert_eq!(file["title"], "Revenue");
    }

    #[test]
    fn totals_stay_out_on_either_side() {
        let quarters = "A1 \"Region\"\nB1 2026\nC1 2027\nD1 \"Total\"\n\
            A2 \"North\"\nB2 1\nC2 2\nD2 =B2+C2  @total\nA3 \"South\"\nB3 4\nC3 5\nD3 =B3+C3  @total\n\
            A4 \"West\"\nB4 4\nC4 5\nD4 =B4+C4  @total\n";
        let session = session(quarters);
        let file = sketch(&session, "A1:D4", "column").unwrap().1;
        assert_eq!(file["categories"], "Plan!A2:A4");
        let of = |col: &str| json!({"name": {"ref": format!("Plan!{col}1")}, "values": format!("Plan!{col}2:{col}4")});
        assert_eq!(file["series"], json!([of("B"), of("C")]));
        // Alone, it is what was asked for.
        let file = sketch(&session, "D1:D4", "column").unwrap().1;
        assert_eq!(file["series"], json!([of("D")]));
    }

    #[test]
    fn the_total_row_of_a_table_stays_out() {
        let cells = "# sheet: Plan\nA1 \"Region\"\nB1 \"Sales\"\nA2 \"North\"\nB2 1\nA3 \"South\"\nB3 2\n\
            A4 \"Total\"\nB4 =SUM(B2:B3)\n";
        let mut files =
            files(&[("plan", cells)], json!({"version": 1, "sheets": [{"id": "plan"}]}));
        files.parts.insert(
            "tables/sales.json".into(),
            json!({"version": 1, "name": "Sales", "ref": "Plan!A1:B4", "columns": ["Region", "Sales"], "totals": true}),
        );
        let (_, session) = open(&files);
        assert_eq!(session.named_tables().len(), 1);
        let file = sketch(&session, "B2", "pie").unwrap().1;
        assert_eq!(file["series"][0]["values"], "Plan!B2:B3");
    }

    #[test]
    fn a_scatter_chart_takes_years_and_hours_are_numbers() {
        let years = session(
            "A1 \"Year\"\nB1 \"Hours\"\nA2 2026\nB2 1.5 fmt:hours\nA3 2027\nB3 2 fmt:hours\n\
            A4 2028\nB4 3 fmt:hours\n",
        );
        let file = sketch(&years, "A1:B4", "scatter").unwrap().1;
        assert_eq!(file["series"][0]["x"], "Plan!A2:A4");
        assert_eq!(file["series"][0]["values"], "Plan!B2:B4");
        let file = sketch(&years, "A1:B4", "column").unwrap().1;
        assert_eq!(file["categories"], "Plan!A2:A4");
    }

    /// The categories and the values of each series of a chart, and its title.
    fn told(cells: &str, range: &str, kind: &str) -> String {
        let file = sketch(&session(cells), range, kind).unwrap().1;
        let text = |value: Option<&Value>| value.and_then(Value::as_str).unwrap_or("-").to_string();
        let series = file["series"].as_array().unwrap().iter();
        let series =
            series.map(|one| format!("{} {}", text(one.get("x")), text(one.get("values"))));
        let all = [text(file.get("categories")), text(file.get("title"))];
        all.into_iter().chain(series).collect::<Vec<_>>().join(" | ").replace("Plan!", "")
    }

    #[test]
    fn years_are_names_when_the_rest_could_be_none() {
        let one = "A1 \"Region\"\nB1 2026\nA2 \"North\"\nB2 5\nA3 \"South\"\nB3 6\n";
        assert_eq!(told(one, "A1:B3", "column"), "A2:A3 | 2026 | - B2:B3");
        let back =
            "A1 \"Region\"\nB1 2026\nC1 2024\nA2 \"North\"\nB2 5\nC2 4\nA3 \"South\"\nB3 6\nC3 3\n";
        assert_eq!(told(back, "A1:C3", "column"), "A2:A3 | - | - B2:B3 | - C2:C3");
        let bare = "A1 \"North\"\nB1 2000\nA2 \"South\"\nB2 1990\n";
        assert_eq!(told(bare, "A1:B2", "column"), "A1:A2 | - | - B1:B2");
        // Beside names, they are left out, but not of a scatter chart.
        let beside = "A1 \"Region\"\nB1 \"Year\"\nC1 \"Sales\"\nA2 \"North\"\nB2 2024\nC2 5\n\
            A3 \"South\"\nB3 2025\nC3 6\nA4 \"West\"\nB4 2026\nC4 7\n";
        assert_eq!(told(beside, "A1:C4", "pie"), "A2:A4 | Sales | - C2:C4");
        assert_eq!(told(beside, "A1:C4", "scatter"), "- | Sales | B2:B4 C2:C4");
    }

    #[test]
    fn an_error_or_a_missing_value_moves_nothing() {
        let wrong = "A1 \"Region\"\nB1 \"Sales\"\nA2 \"North\"\nB2 1\nA3 =1/0\nB3 =1/0\nA4 \"West\"\nB4 3\n";
        assert_eq!(told(wrong, "A1:B4", "column"), "A2:A4 | Sales | - B2:B4");
        let none = "A1 \"Region\"\nB1 \"Sales\"\nA2 \"North\"\nB2 \"n/a\"\nA3 \"South\"\nB3 5\nA4 \"West\"\nB4 6\n";
        assert_eq!(told(none, "A1:B4", "column"), "A2:A4 | Sales | - B2:B4");
        assert_eq!(told(none, "B1:B4", "column"), "- | Sales | - B2:B4");
    }

    #[test]
    fn a_heading_and_a_remark_stay_out_wherever_they_stand() {
        let table = "A3 \"Region\"\nB3 \"Revenue\"\nC3 \"Cost\"\nA4 \"North\"\nB4 1\nC4 2\n\
            A5 \"South\"\nB5 3\nC5 4\nA6 \"West\"\nB6 3\nC6 4\nA7 \"All\"\nB7 =SUM(B4:B6)  @total\n\
            C7 =SUM(C4:C6)  @total\nA8 \"Source: ledger\"\n";
        for heading in
            ["B1 \"Sales by region\"\n", "A1 \"Sales\"\nC1 2027-01-31\n", "A1 \"Sales\"\n"]
        {
            let cells = format!("{heading}{table}");
            assert_eq!(
                told(&cells, "A1:C8", "column"),
                "A4:A6 | - | - B4:B6 | - C4:C6",
                "{heading}"
            );
        }
        // A blank row under the names is no reason to lose them.
        let spaced = "A1 \"Region\"\nB1 \"Sales\"\nA3 \"North\"\nB3 5\nA4 \"South\"\nB4 6\nA5 \"West\"\nB5 7\n";
        assert!(told(spaced, "A1:B5", "column").contains("| Sales |"));
        // The cells of a merged heading stand for the table under it.
        let under =
            "A1 \"Sales\"\nA2 \"Region\"\nB2 \"Revenue\"\nA3 \"North\"\nB3 5\nA4 \"South\"\nB4 6\n";
        assert_eq!(told(under, "A1:B1", "column"), "A3:A4 | Revenue | - B3:B4");
    }

    #[test]
    fn a_scatter_chart_finds_its_days() {
        let days = "A1 \"Site\"\nB1 \"Date\"\nC1 \"Reading\"\nA2 \"One\"\nB2 2027-01-01\nC2 5\n\
            A3 \"Two\"\nC3 6\nA4 \"Three\"\nB4 2027-01-03\nC4 7\n";
        assert_eq!(told(days, "A1:C4", "scatter"), "- | Reading | B2:B4 C2:C4");
    }

    #[test]
    fn a_long_table_is_found_from_one_cell_at_once() {
        let mut cells = "A1 \"Region\"\nB1 \"Sales\"\nF1 \"Note\"\n".to_string();
        for row in 2..20_000 {
            cells += &format!("A{row} \"Region {row}\"\nB{row} {row}\n");
        }
        let session = session(&cells);
        let start = std::time::Instant::now();
        let file = sketch(&session, "B9", "column").unwrap().1;
        assert_eq!(file["categories"], "Plan!A2:A19999");
        assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
    }

    #[test]
    fn cells_without_numbers_make_no_chart() {
        let session = session(TRIPS);
        assert!(
            sketch(&session, "A1:A4", "column").unwrap_err().starts_with("There are no numbers")
        );
        assert!(
            sketch(&session, "K1:L4", "column").unwrap_err().starts_with("There are no numbers")
        );
        let why = sketch(&session, "A1:B4", "scatter").unwrap_err();
        assert!(why.starts_with("A scatter chart needs two"), "{why}");
    }
}
