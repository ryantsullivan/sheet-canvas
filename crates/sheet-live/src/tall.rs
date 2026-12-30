//! Rows that nobody gave a height grow with their text, as in Excel: where a cell breaks its text into
//! lines, or shows it large. Nothing is written for it, so a row is low again once its text is short.

use std::collections::BTreeMap;
use std::ops::Range;

use serde_json::Value;
use sheet_chart::text::width;
use sheet_model::cells::{CellLine, Content};
use sheet_model::style::Role;
use sheet_model::{CellPos, CellRange, CellValue};

use crate::draw::{GRID_SIZE, PAD, PILL, ROW, Sizes};
use crate::limits;
use crate::marks::Mark;
use crate::merges;
use crate::session::Session;

/// How many texts of a sheet are broken into lines, so that a long list of notes stays quick.
const MOST_WRAPPED: usize = 20_000;
/// The highest that a row becomes by itself, as in Excel.
const HIGHEST: f64 = 545.0;
/// The room above and below the text of a cell together.
const ROOM: f64 = 4.0;
/// The button on the header of a table, beside its text.
pub(crate) const BUTTON: f64 = 18.0;

/// What of a cell's look decides how tall its text is.
#[derive(Clone, Copy, PartialEq)]
struct Shape {
    /// Somebody set the cell to wrap.
    asked: bool,
    /// The kit wraps cells like this one.
    usual: bool,
    pixels: f64,
    bold: bool,
    indent: f64,
}

/// What the look of a cell comes from: its style and its role.
type Looks<'a> = (Option<&'a str>, Option<Role>);

/// The rows without a height of their own that need more than the usual one, with what they need.
pub(crate) fn grown(session: &Session, sheet: &str, sizes: &Sizes) -> Vec<(u32, u32, f64)> {
    let settings = session.files().parts.get(&format!("sheets/{sheet}.json"));
    let merged = merges::listed(settings);
    let name = session.sheet_name(sheet).to_lowercase();
    let tables = session.tables().into_iter().map(|(_, table)| table.at);
    let heads: Vec<CellRange> = tables
        .filter(|at| at.sheet.to_lowercase() == name)
        .map(|at| {
            CellRange::new(at.range.start, CellPos::new(at.range.start.row, at.range.end.col))
        })
        .collect();
    let points = session.kit().font.size;
    let mut shapes: BTreeMap<Looks, Shape> = BTreeMap::new();
    // Most cells look like the one before.
    let mut last: Option<(Looks, Shape)> = None;
    let mut out: BTreeMap<u32, f64> = BTreeMap::new();
    let mut left = MOST_WRAPPED;
    let mut marks: Option<BTreeMap<CellPos, Mark>> = None;
    let cells = session.cells(sheet);
    for (pos, line) in cells {
        if line.content == Content::Blank {
            continue;
        }
        let key = (line.style.as_deref(), line.role);
        let shape = match last {
            Some((same, shape)) if same == key => shape,
            _ => *shapes.entry(key).or_insert_with(|| shape_of(session, line, points)),
        };
        last = Some((key, shape));
        let tall = (shape.pixels * 1.4).round();
        let wraps = shape.asked || shape.usual;
        if !wraps && tall + ROOM <= ROW || sizes.has_height(pos.row) {
            continue;
        }
        let area = merged.iter().find(|area| area.contains(*pos));
        // One over several rows has the room of them all, and only the first cell of one shows.
        if area.is_some_and(|area| area.rows() > 1 || area.start != *pos) {
            continue;
        }
        let mut lines = 1;
        let could = matches!(line.content, Content::Text(_) | Content::Formula(_));
        if wraps && could && left > 0 {
            let value = session.value(sheet, *pos);
            // Words that run on over an empty cell are whole on one line.
            let next = CellPos::new(pos.row, pos.col + 1);
            let beside = || area.is_some() || session.value(sheet, next) != CellValue::Blank;
            if let CellValue::Text(text) = &value
                && (shape.asked || text.contains('\n') || beside())
            {
                left -= 1;
                let end = area.map_or(pos.col, |area| area.end.col);
                let wide: f64 = (pos.col..=end).map(|col| sizes.column(col)).sum();
                let button = if heads.iter().any(|row| row.contains(*pos)) { BUTTON } else { 0.0 };
                // A choice in color has some of the color at both ends.
                let marks = marks.get_or_insert_with(|| {
                    let mut marks = BTreeMap::new();
                    if let Some(used) = session.used(sheet) {
                        limits::mark(session, sheet, used, &mut marks);
                    }
                    marks
                });
                let is_colored = marks.get(pos).is_some_and(|mark| mark.pill.is_some());
                let pill = if is_colored { PILL * 2.0 } else { 0.0 };
                let room = wide - PAD * 2.0 - button - pill - shape.indent;
                if room > shape.pixels {
                    let bold = bold_in(&line.content, shape.bold);
                    lines = lines_in(text, room, shape.pixels, bold);
                }
            }
        }
        let need = (lines as f64 * tall + ROOM).min(HIGHEST);
        if need > ROW {
            let row = out.entry(pos.row).or_insert(need);
            *row = row.max(need);
        }
    }
    let mut runs: Vec<(u32, u32, f64)> = Vec::new();
    for (row, size) in out {
        match runs.last_mut() {
            Some((_, to, same)) if *to + 1 == row && *same == size => *to = row,
            _ => runs.push((row, row, size)),
        }
    }
    runs
}

/// Which characters of a text are bold, by where they are in it.
fn bold_in(content: &Content, whole: bool) -> impl Fn(usize) -> bool {
    let mut parts: Vec<Range<usize>> = Vec::new();
    if let Content::Text(words) = content
        && words.is_marked()
        && !whole
    {
        let mut end = 0;
        for (text, mark) in words.runs() {
            end += text.len();
            if mark.bold {
                parts.push(end - text.len()..end);
            }
        }
    }
    move |at| {
        // Most texts have none.
        whole
            || !parts.is_empty()
                && parts[parts.partition_point(|p| p.end <= at)..]
                    .first()
                    .is_some_and(|p| p.start <= at)
    }
}

/// How many lines `wrap` in `draw.rs` makes of a text. It adds up the widths of the characters, so that
/// it goes through each text once.
fn lines_in(text: &str, room: f64, pixels: f64, bold: impl Fn(usize) -> bool) -> usize {
    let wide = |at: usize, c: char| width(c.encode_utf8(&mut [0; 4]), pixels, bold(at));
    let mut at = 0;
    let mut lines = 0;
    for paragraph in text.split('\n') {
        lines += 1;
        let mut line = 0.0;
        for word in paragraph.split_inclusive(' ') {
            let whole: f64 = word.trim_end().char_indices().map(|(i, c)| wide(at + i, c)).sum();
            if line > 0.0 && line + whole > room {
                lines += 1;
                line = 0.0;
            }
            for c in word.chars() {
                let more = wide(at, c);
                at += c.len_utf8();
                if line > 0.0 && c != ' ' && line + more > room {
                    lines += 1;
                    line = 0.0;
                }
                line += more;
            }
        }
        at += 1;
    }
    lines
}

fn shape_of(session: &Session, line: &CellLine, points: f64) -> Shape {
    // Without its content, a check that fails looks like any other.
    let look = session.look(line, &CellValue::Blank);
    let own = line.style.as_ref().and_then(|name| session.styles().remove(name));
    Shape {
        asked: own.is_some_and(|own| own.wrap == Some(true)),
        usual: look.wrap == Some(true),
        pixels: look.size.map_or(GRID_SIZE, |size| (size / points * GRID_SIZE * 2.0).round() / 2.0),
        bold: look.bold == Some(true),
        indent: f64::from(look.indent.unwrap_or(0)) * 9.0,
    }
}

/// Whether a list of rows gives each of them a height, or hides it.
pub(crate) fn has_own(band: &Value) -> bool {
    band.get("size").is_some_and(Value::is_number)
        || ["hidden", "filtered"].iter().any(|key| band.get(*key) == Some(&Value::Bool(true)))
}

/// The rows that a band of a sheet's settings covers.
pub(crate) fn rows_of(band: &Value) -> Option<(u32, u32)> {
    let range = band.get("range")?.as_str()?;
    let (a, b) = range.split_once(':').unwrap_or((range, range));
    Some((a.parse().ok()?, b.parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::wrap;

    #[test]
    fn lines_are_counted_as_they_are_drawn() {
        for text in ["Revenue per bike", "Incomprehensible\nx", "a b", "", "one\n\ntwo  three four"]
        {
            for room in [20.0, 45.0, 90.0, 400.0] {
                let drawn = wrap(text, room, |text| width(text, 13.0, false));
                assert_eq!(
                    lines_in(text, room, 13.0, |_| false),
                    drawn.len(),
                    "{text:?} in {room}"
                );
            }
        }
    }
}
