//! Columns as wide as what they show, for a layout that asks for `"fit"`. A double click on the edge of a
//! column does the same on the page, where `neededWidth` in `grid/src/paint.ts` measures.

use std::collections::BTreeMap;

use serde_json::Value;
use sheet_chart::text::width;
use sheet_model::address::col_number;
use sheet_model::cells::{CellLine, Content};
use sheet_model::style::CellStyle;
use sheet_model::{CellPos, CellRange, CellValue, MAX_COLS};

use crate::build::set_auto;
use crate::draw::{CHECK, GRID_SIZE, ICON_ROOM, PAD, PILL};
use crate::page::{Axis, STYLES, bands, format_in};
use crate::scene::SPARK;
use crate::session::{Draft, Refused};
use crate::tall::BUTTON;
use crate::{merges, tables};

/// How far down a sheet its cells are measured.
const MOST_ROWS: u32 = 2000;
/// The narrowest and the widest that a column becomes by itself. Longer text is for a person to give room.
const NARROWEST: f64 = 40.0;
const WIDEST: f64 = 420.0;
/// The digits that a plain number is given room for. It is rounded to what fits.
const DIGITS: usize = 10;

/// Makes the columns from `first` to `last` fit what they show once `draft` is in place. One that holds
/// nothing stays as it is, and so does one that is hidden.
pub(crate) fn columns(
    draft: &mut Draft,
    id: &str,
    (first, last): (u32, u32),
) -> Result<(), Refused> {
    let wide = needs(draft, id, (first, last));
    let hidden = |list: &[Value], col: u32| {
        list.iter().any(|band| {
            let range = band.get("range").and_then(Value::as_str).unwrap_or_default();
            let (a, b) = range.split_once(':').unwrap_or((range, range));
            let (a, b) = (col_number(a), col_number(b));
            band.get("hidden") == Some(&Value::Bool(true))
                && a.zip(b).is_some_and(|(a, b)| (a..=b).contains(&col))
        })
    };
    bands(draft, id, Axis::Col, |list, _, read, write| {
        for (col, need) in wide {
            if !hidden(list, col) {
                set_auto(list, col, need.clamp(NARROWEST, WIDEST), read, write);
            }
        }
    })
}

fn needs(draft: &mut Draft, id: &str, (first, last): (u32, u32)) -> BTreeMap<u32, f64> {
    let session = draft.session();
    let merged = merges::on(draft, id);
    let area = CellRange::new(CellPos::new(1, first), CellPos::new(MOST_ROWS, last.min(MAX_COLS)));
    let parts = tables::parts(session, id, area);
    // What the cells hold now, with the looks that this change gives them.
    let mut lines: BTreeMap<CellPos, CellLine> = BTreeMap::new();
    let everywhere = CellRange::new(CellPos::new(1, 1), CellPos::new(MOST_ROWS, MAX_COLS));
    lines
        .extend(session.held(id, everywhere).into_iter().map(|(at, line)| (at, line.into_owned())));
    if let Some(sheet) = draft.sheet(id) {
        let own = sheet.cells.range(everywhere.start..=everywhere.end);
        lines.extend(own.map(|(at, line)| (*at, line.clone())));
    }
    let ends = |of: fn(&CellPos) -> u32| lines.keys().map(of).max().unwrap_or(1);
    let used =
        CellRange::new(CellPos::new(1, 1), CellPos::new(ends(|at| at.row), ends(|at| at.col)));
    let marks = session.marks(id, used);
    // How many cells of a row show something. An empty checkbox does.
    let mut filled: BTreeMap<u32, u32> = BTreeMap::new();
    for (at, _) in marks.iter().filter(|(_, mark)| mark.check == Some(false)) {
        if session.value(id, *at) == CellValue::Blank {
            *filled.entry(at.row).or_default() += 1;
        }
    }
    lines.retain(|at, line| {
        let shows = line.content != Content::Blank || session.value(id, *at) != CellValue::Blank;
        *filled.entry(at.row).or_default() += u32::from(shows);
        shows
    });
    let mut out: BTreeMap<u32, f64> = BTreeMap::new();
    for (at, line) in lines.iter().filter(|(at, _)| area.contains(**at)) {
        // A merged cell has the room of its other columns too.
        if merged.iter().any(|range| range.contains(*at)) {
            continue;
        }
        let value = session.value(id, *at);
        let part = parts.get(at).copied();
        // A title or a note alone in its row runs on over the empty cells beside it.
        let is_text = matches!(value, CellValue::Text(_));
        if is_text && part.is_none() && filled.get(&at.row) == Some(&1) {
            continue;
        }
        let mark = marks.get(at);
        let need = if mark.is_some_and(|mark| mark.check.is_some()) {
            CHECK + PAD * 2.0
        } else if mark.is_some_and(|mark| mark.spark.is_some()) {
            SPARK
        } else {
            let look = look(draft, line, &value, part);
            if look.wrap == Some(true) && part != Some("header") {
                continue;
            }
            let size =
                look.size.map_or(GRID_SIZE, |size| size / session.kit().font.size * GRID_SIZE);
            let mut text = text(draft, line, &value);
            if matches!(value, CellValue::Number(_)) {
                // Every digit of a number is as wide as the widest, so that columns of them line up.
                text = text.replace(|c: char| c.is_ascii_digit(), "0");
            }
            let has_bold = match &line.content {
                Content::Text(words) => words.runs().any(|(_, mark)| mark.bold),
                _ => false,
            };
            let bold = look.bold == Some(true) || has_bold;
            let widest = |parts: &mut dyn Iterator<Item = &str>| {
                parts.map(|part| width(part, size, bold)).fold(0.0, f64::max)
            };
            let whole = widest(&mut text.lines());
            // A header can break between its words, and gets room for two lines.
            let wide = match look.wrap {
                Some(true) => widest(&mut text.split_whitespace()).max(whole * 0.6),
                _ => whole,
            };
            let beside = [
                (part == Some("header"), BUTTON),
                (mark.is_some_and(|mark| mark.icon.is_some()), ICON_ROOM),
                (mark.is_some_and(|mark| mark.pill.is_some()), PILL * 2.0),
            ];
            let beside: f64 = beside.iter().filter(|(is, _)| *is).map(|(_, room)| room).sum();
            wide + beside + f64::from(look.indent.unwrap_or(0)) * 9.0 + PAD * 2.0 + 2.0
        };
        let most = out.entry(at.col).or_insert(0.0);
        *most = most.max(need.ceil());
    }
    out
}

/// How a cell looks with the styles that `draft` has.
fn look(draft: &Draft, line: &CellLine, value: &CellValue, part: Option<&str>) -> CellStyle {
    let session = draft.session();
    let own = line.style.as_ref().and_then(|name| {
        let styles = draft.parts.get(STYLES)?.as_ref()?;
        serde_json::from_value(styles.get("styles")?.get(name)?.clone()).ok()
    });
    let mut look = session.look(line, value);
    if let Some(own) = own {
        look = look.with(&own);
    }
    match part {
        Some(part) => session.table_style(part).with(&look),
        None => look,
    }
}

fn text(draft: &Draft, line: &CellLine, value: &CellValue) -> String {
    let session = draft.session();
    if let Some(format) = format_in(draft, line.format.as_ref()) {
        return format.show(value).text;
    }
    let text = session.show(Some(line), value).text;
    let is_plain = session.shown_in(Some(line)).is_some_and(|format| format.is_general());
    match value {
        CellValue::Number(_) if is_plain && text.contains('.') => {
            text.chars().take(DIGITS).collect()
        }
        _ => text,
    }
}
