//! How the numbers of a workbook are made, for Claude's `explain` and for the page: one cell by its
//! formula and what it reads, and a tile of a dashboard by the figures on it, each with its cell.

use serde::Serialize;
use serde_json::{Value, json};
use sheet_model::calc::CellRef;
use sheet_model::files::{Dashboard, Item, Tile, TileKind};
use sheet_model::numfmt::NumberFormat;
use sheet_model::{CellPos, CellRange, CellValue};
use sheet_trace::Model;

use crate::board::{self, Asked, Shows};
use crate::chart;
use crate::session::{Refused, Session};
use crate::target::{self, Target};

/// The most figures of one series or column that are listed.
const MOST: usize = 2_000;

/// The workbook as `sheet-trace` reads it.
pub fn model(session: &Session) -> Model<'_> {
    Model::with_results(session.book(), session.kit(), session.results(), |at| session.value_at(at))
}

/// How the value of one cell is made. Where an error began comes with what the calculation said of it.
pub fn cell(session: &Session, model: &Model, text: &str) -> Result<Value, Refused> {
    let at = target::resolve(session, text)?;
    let sheet = session.index(&at.sheet).ok_or_else(|| {
        Refused(format!("The sheet of `{text}` is not in this workbook any more."))
    })?;
    if at.range.start != at.range.end {
        return Err(Refused(format!(
            "`{text}` is {}, and explain takes one cell. Use trace for a range.",
            session.address(&at.sheet, at.range)
        )));
    }
    let found = sheet_trace::explain(model, CellRef { sheet, cell: at.range.start });
    let mut out = json!(found);
    // The calculation's words for a formula that cannot be read are its own, and `why` says it already.
    let failed = found.error.and_then(|error| session.failed().get(&error.at));
    if let Some(why) = failed.filter(|why| !why.starts_with("The formula cannot be read")) {
        out["error"]["detail"] = why.as_str().into();
    }
    if let Some(problem) = session.calc_problem() {
        out["notCalculated"] = problem.into();
    }
    Ok(out)
}

/// The most cells that are marked as typed over.
const MOST_MARKED: usize = 1_000;

/// The values that stand where a formula was, or should be, for the page to mark.
pub fn typed_over(session: &Session) -> Vec<Value> {
    let model = model(session);
    let ids = session.book().sheet_order();
    let found = sheet_trace::typed_over(&model).into_iter().take(MOST_MARKED);
    let answer = found.map(|over| {
        json!({
            "sheet": ids[over.at.sheet as usize],
            "row": over.at.cell.row,
            "col": over.at.cell.col,
            "from": over.from.cell.to_string(),
            "formula": over.formula,
        })
    });
    answer.collect()
}

/// A cell by its sheet and the hidden ids of its row and column, which stay when it gets a new address.
pub type Spot = (String, String, String);

/// The same for a panel that stays open: once it has the `spot` of a cell, that is the one explained,
/// wherever rows, columns and names of sheets have taken it.
pub fn followed(session: &Session, text: &str, spot: Option<Spot>) -> Result<Value, Refused> {
    let (at, spot) = match spot {
        Some((sheet, row, col)) => {
            let axes = session.wire().axes(&sheet);
            let pos = axes.rows.place(&row).zip(axes.cols.place(&col));
            let pos = pos.filter(|_| session.index(&sheet).is_some());
            let (row_at, col_at) = pos.ok_or_else(|| Refused("This cell was deleted.".into()))?;
            let range = CellRange::cell(CellPos::new(row_at, col_at));
            (session.address(&sheet, range), (sheet, row, col))
        }
        None => {
            let Target { sheet, range } = target::resolve(session, text)?;
            let axes = session.wire().axes(&sheet);
            let ids = (axes.rows.id(range.start.row), axes.cols.id(range.start.col));
            (text.to_string(), (sheet, ids.0, ids.1))
        }
    };
    let mut out = cell(session, &model(session), &at)?;
    out["spot"] = json!(spot);
    Ok(out)
}

/// The figures on a tile, to pick one from.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Figures {
    /// What the tile is called.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The cell of the one number or text that the tile is about.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub main: Option<String>,
    /// What the tile shows of it, which can be in a number format of the tile's own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shows: Option<String>,
    /// The others: a series of a chart, or a column of a table.
    pub groups: Vec<Group>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Group {
    pub name: String,
    pub figures: Vec<Figure>,
    /// How many more there are than are listed.
    #[serde(skip_serializing_if = "is_zero")]
    pub more: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Figure {
    /// `Plan!B4`, to explain it by.
    pub cell: String,
    /// What it is a figure of, such as `Mar 2026`.
    pub name: String,
    pub shows: String,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// The figures on a tile of a dashboard, in the order it shows them. Those without a value are left
/// out.
pub fn figures(session: &Session, id: &str, tile: &str, asked: &Asked) -> Result<Figures, Refused> {
    let file = board::file(session, id)?;
    let known = file.tiles.iter().filter_map(Item::known).find(|t| t.id == tile);
    let tile = known.ok_or_else(|| Refused("There is no such tile.".into()))?;
    let title = tile.title.as_ref().and_then(|words| chart::words(session, words).ok());
    let mut out = Figures { title: title.filter(|t| !t.is_empty()), ..Figures::default() };
    match &tile.kind {
        TileKind::Kpi { value, compare, trend, .. } => {
            out.main = Some(first(session, value)?);
            let (shown, other) = match board::tile(session, &file, tile, asked).shows {
                Shows::Kpi { value, compare, .. } => (value, compare.map(|c| c.other)),
                _ => (None, None),
            };
            out.shows = shown;
            // The tile says itself what of it cannot be read.
            if let Some((against, at)) =
                compare.as_ref().and_then(|c| Some((c, target::resolve(session, &c.to).ok()?)))
            {
                let label = against.label.as_ref().and_then(|l| chart::words(session, l).ok());
                let name = label.filter(|l| !l.is_empty()).unwrap_or_else(|| "Other value".into());
                let mut against =
                    group(session, "Compared with", &at.sheet, &[at.range.start], |_| name.clone());
                if let (Some(figure), Some(other)) = (against.figures.first_mut(), other) {
                    figure.shows = other;
                }
                out.groups.push(against);
            }
            let trend = trend.as_ref().and_then(|trend| {
                let at = chart::cells(session, trend).ok()?;
                Some((chart::each(session, &at).ok()?, at))
            });
            if let Some((all, at)) = trend {
                let name = |n: usize| beside(session, &at, all[n]);
                out.groups.push(group(session, "Trend", &at.sheet, &all, name));
            }
        }
        TileKind::Chart { chart } => {
            let spec = chart::spec(session, chart)?;
            let (data, _) = chart::data(session, &spec);
            out.title = out.title.or_else(|| spec.title.clone());
            let found = chart::drawn(session, &spec).series;
            for (i, ((values, across), drawn)) in found.into_iter().zip(&data.series).enumerate() {
                // The tile says itself which of its series cannot be read.
                let Ok((at, all)) = values else { continue };
                let across = across.and_then(Result::ok).map(|(at, all)| (all, at.sheet));
                let named = |n: usize| {
                    let x = across
                        .as_ref()
                        .and_then(|(all, sheet)| Some(session.shown(sheet, *all.get(n)?).text));
                    let category = || Some(data.categories.get(n)?.text.clone());
                    let name = x.or_else(category).filter(|name| !name.is_empty());
                    name.unwrap_or_else(|| beside(session, &at, all[n]))
                };
                let name = match drawn.name.as_str() {
                    "" => format!("Series {}", i + 1),
                    name => name.to_string(),
                };
                out.groups.push(group(session, &name, &at.sheet, &all, named));
            }
        }
        TileKind::Table { .. } => out.groups = columns(session, &file, tile, asked)?,
        TileKind::Note { text } => {
            out.main = text.cell().map(|cell| first(session, cell)).transpose()?;
        }
    }
    out.groups.retain(|group| !group.figures.is_empty());
    Ok(out)
}

/// The columns of a table tile that hold numbers, with the rows it shows.
fn columns(
    session: &Session,
    file: &Dashboard,
    tile: &Tile,
    asked: &Asked,
) -> Result<Vec<Group>, Refused> {
    let found = board::table_rows(session, file, tile, asked)?;
    let sheet = &found.at.sheet;
    let shown = &found.rows[..found.rows.len().min(board::most_rows(tile, asked))];
    // What a row is called: its texts and dates up to the numbers, or else those right after some.
    let (mut names, mut named): (Vec<u32>, bool) = (Vec::new(), false);
    let mut numbers = Vec::new();
    for (col, column) in &found.columns {
        // One `n/a` among the numbers, or one error among the names, does not change what they are.
        let (mut figures, mut has_number, mut has_name) = (Vec::new(), false, false);
        for &row in shown {
            let pos = CellPos::new(row, *col);
            match session.value(sheet, pos) {
                CellValue::Number(_) if is_day(session, sheet, pos) => has_name = true,
                CellValue::Number(_) => {
                    has_number = true;
                    figures.push(pos);
                }
                CellValue::Error { .. } => figures.push(pos),
                CellValue::Blank => {}
                _ => has_name = true,
            }
        }
        if has_number || (!has_name && !figures.is_empty()) {
            numbers.push((&column.name, figures));
            named = !names.is_empty();
        } else if has_name && !named {
            names.push(*col);
        }
    }
    let name = |row: u32| {
        let texts = names.iter().map(|col| session.shown(sheet, CellPos::new(row, *col)).text);
        let texts: Vec<String> = texts.filter(|text| !text.is_empty()).collect();
        if texts.is_empty() { format!("Row {row}") } else { texts.join(", ") }
    };
    let groups = numbers.into_iter().map(|(column, cells)| {
        let mut out = group(session, column, sheet, &cells, |n| name(cells[n].row));
        out.more += found.rows.len() - shown.len();
        out
    });
    Ok(groups.collect())
}

fn is_day(session: &Session, sheet: &str, pos: CellPos) -> bool {
    let code = chart::code_at(session, sheet, pos).unwrap_or_default();
    NumberFormat::parse(&code).is_ok_and(|format| format.is_day())
}

/// `named` says what the figure in a cell is called, by the cell's place among `cells`.
fn group(
    session: &Session,
    name: &str,
    sheet: &str,
    cells: &[CellPos],
    named: impl Fn(usize) -> String,
) -> Group {
    let mut out = Group { name: name.to_string(), ..Group::default() };
    for (n, &pos) in cells.iter().enumerate() {
        if session.value(sheet, pos) == CellValue::Blank {
            continue;
        }
        if out.figures.len() == MOST {
            out.more += 1;
            continue;
        }
        let cell = session.address(sheet, CellRange::cell(pos));
        out.figures.push(Figure { cell, name: named(n), shows: session.shown(sheet, pos).text });
    }
    out
}

/// The address of the first cell that a text means, as a tile that shows one value reads it.
fn first(session: &Session, text: &str) -> Result<String, Refused> {
    let Target { sheet, range } = target::resolve(session, text)?;
    Ok(session.address(&sheet, CellRange::cell(range.start)))
}

/// The nearest text or date before a cell of a range: on its left, or above it when the range is a row.
fn beside(session: &Session, at: &Target, pos: CellPos) -> String {
    let is_row = at.range.start.row == at.range.end.row && at.range.start.col != at.range.end.col;
    let before: Vec<CellPos> = match is_row {
        true => (1..at.range.start.row).rev().map(|row| CellPos::new(row, pos.col)).collect(),
        false => (1..at.range.start.col).rev().map(|col| CellPos::new(pos.row, col)).collect(),
    };
    let says = |pos: &CellPos| match session.value(&at.sheet, *pos) {
        CellValue::Text(_) => true,
        CellValue::Number(_) => is_day(session, &at.sheet, *pos),
        _ => false,
    };
    let name = before.iter().find(|pos| says(pos)).map(|pos| session.shown(&at.sheet, *pos).text);
    name.unwrap_or_else(|| session.address(&at.sheet, CellRange::cell(pos)))
}
