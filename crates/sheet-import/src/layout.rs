//! Sizes, outline groups, frozen panes and merges of a sheet.

use std::collections::BTreeMap;

use sheet_model::address::{col_name, col_number};
use sheet_model::files::{Band, Freeze, Print, SheetSettings};
use sheet_model::{CellPos, CellRange, MAX_COLS, MAX_ROWS};

use crate::xml::Node;

/// The sizes that a column and a row have here when nothing says another, in pixels.
const USUAL: [f64; 2] = [96.0, 24.0];

/// What a row or a column has of its own.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Line {
    /// In CSS pixels.
    pub size: Option<f64>,
    pub hidden: bool,
    pub level: u8,
    /// The mark that Excel puts beside a closed group, on the line that sums it up.
    pub closes: bool,
}

pub type Lines = BTreeMap<u32, Line>;

impl Line {
    pub fn read(node: &Node, size: Option<f64>) -> Self {
        Self {
            size,
            hidden: node.is_on("hidden"),
            level: node.whole("outlineLevel").unwrap_or(0).min(7) as u8,
            closes: node.is_on("collapsed"),
        }
    }
}

/// How wide a digit of the workbook's font is, which Excel measures columns in.
pub fn digit(styles: Option<&Node>) -> f64 {
    let font = styles.and_then(|styles| styles.at(&["fonts", "font"]));
    let size = font.and_then(|font| font.child("sz")?.number("val")).unwrap_or(11.0);
    let of_height = match font.and_then(|font| font.val("name")).unwrap_or("Calibri") {
        "Arial Narrow" => 0.456,
        "Calibri" | "Aptos Narrow" | "Times New Roman" | "Garamond" => 0.507,
        "Verdana" => 0.636,
        _ => 0.556,
    };
    (size * 96.0 / 72.0 * of_height).floor().max(1.0)
}

/// The columns that have something of their own.
pub fn columns(cols: Option<&Node>, digit: f64, usual: Option<f64>) -> Lines {
    let mut lines = Lines::new();
    for col in cols.iter().flat_map(|cols| cols.all("col")) {
        let (first, last) = (col.whole("min").unwrap_or(0), col.whole("max").unwrap_or(0));
        let width = col.number("width").filter(|width| *width > 0.0).map(|w| (w * digit).round());
        // Excel lists all the others as well when one format covers the sheet.
        let line = Line::read(col, width.filter(|width| Some(*width) != usual));
        if line != Line::default() {
            lines.extend((first.max(1)..=last.min(MAX_COLS)).map(|at| (at, line)));
        }
    }
    lines
}

/// Gives the size that a sheet chose for all its lines to those that have none, up to the `last` in use.
pub fn give(lines: &mut Lines, size: f64, last: u32) {
    for at in 1..=last {
        lines.entry(at).or_default().size.get_or_insert(size);
    }
}

pub fn settings(sheet: &[Node], columns: &Lines, rows: &Lines) -> SheetSettings {
    let part = |name: &str| sheet.iter().find(|part| part.name == name);
    let view = part("sheetViews").and_then(|views| views.child("sheetView"));
    let outline = part("sheetPr").and_then(|own| own.child("outlinePr"));
    let is_after = |name: &str| outline.and_then(|own| own.flag(name)) != Some(false);
    let merged = part("mergeCells").into_iter().flat_map(|merges| merges.all("mergeCell"));
    let merged = merged.filter_map(|merge| merge.attr("ref")?.parse().ok());
    SheetSettings {
        columns: bands(columns, USUAL[0], is_after("summaryRight"), MAX_COLS, col_name),
        rows: bands(rows, USUAL[1], is_after("summaryBelow"), MAX_ROWS, |row| row.to_string()),
        freeze: view.and_then(freeze),
        merges: merged.collect(),
        gridlines: view.is_some_and(|v| v.flag("showGridLines") == Some(false)).then_some(false),
        ..SheetSettings::default()
    }
}

/// What Excel prints of a sheet, from the two names it keeps for that. Rows that repeat because they are
/// frozen need no word, as they do so here too.
pub fn print(area: Option<&str>, titles: Option<&str>, freeze: Option<&Freeze>) -> Option<Print> {
    let areas = parts(area.unwrap_or_default());
    let areas: Vec<CellRange> = areas.iter().filter_map(|text| area_of(text)).collect();
    let (mut rows, mut columns) = (None, None);
    for text in parts(titles.unwrap_or_default()) {
        if text.starts_with(|c: char| c.is_ascii_digit()) {
            rows = Some(text);
        } else if text.contains(':') {
            columns = Some(text);
        }
    }
    let frozen = freeze.map(|own| format!("1:{}", own.rows));
    let rows = rows.filter(|rows| Some(rows) != frozen.as_ref());
    let is_some = !areas.is_empty() || rows.is_some() || columns.is_some();
    is_some.then(|| Print { areas, rows, columns, other: Default::default() })
}

/// `A1:F20`, or the columns `A:F` or the rows `1:20` as far as a sheet goes.
fn area_of(text: &str) -> Option<CellRange> {
    if let Ok(range) = text.parse() {
        return Some(range);
    }
    let (a, b) = text.split_once(':')?;
    let (first, last) = match (col_number(a), col_number(b)) {
        (Some(a), Some(b)) => (CellPos::new(1, a), CellPos::new(MAX_ROWS, b)),
        _ => (CellPos::new(a.parse().ok()?, 1), CellPos::new(b.parse().ok()?, MAX_COLS)),
    };
    let on_sheet = |at: CellPos| (1..=MAX_ROWS).contains(&at.row) && at.col <= MAX_COLS;
    (on_sheet(first) && on_sheet(last)).then(|| CellRange::new(first, last))
}

/// The places in `'A, b'!$A$1:$B$2,'A, b'!$D$1`, without the sheet and the `$`.
fn parts(text: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut quoted = false;
    for c in text.trim().chars() {
        match c {
            '\'' => quoted = !quoted,
            _ if quoted => {}
            ',' => out.push(String::new()),
            // What came before was the name of the sheet.
            '!' => out.last_mut().expect("there is always one").clear(),
            '$' => {}
            c => out.last_mut().expect("there is always one").push(c),
        }
    }
    out.retain(|part| !part.is_empty() && !part.contains('#'));
    out
}

fn freeze(view: &Node) -> Option<Freeze> {
    let pane = view.child("pane")?;
    let is_frozen = matches!(pane.attr("state"), Some("frozen" | "frozenSplit"));
    let split = |name: &str| pane.number(name).unwrap_or(0.0).max(0.0) as u32;
    let (rows, cols) = (split("ySplit"), split("xSplit"));
    let is_some = is_frozen && rows + cols > 0 && rows < MAX_ROWS && cols < MAX_COLS;
    is_some.then(|| Freeze { rows, cols, other: Default::default() })
}

/// Neighbours that are the same become one entry. Excel marks a closed group on the line after it, or
/// before it, and hides its lines. Here the group's own lines say that it is closed.
fn bands(
    lines: &Lines,
    usual: f64,
    is_after: bool,
    last: u32,
    name: impl Fn(u32) -> String,
) -> Vec<Band> {
    let all = lines;
    let mut lines = lines.clone();
    let mut closed: BTreeMap<u32, ()> = BTreeMap::new();
    let hidden = |at: &u32| all.get(at).is_some_and(|own| own.hidden);
    let marks: Vec<u32> = lines.iter().filter(|(_, own)| own.closes).map(|(at, _)| *at).collect();
    for mark in marks {
        let step = |at: u32| if is_after { at.checked_sub(1) } else { Some(at + 1) };
        let level_at = |at: u32| lines.get(&at).map_or(0, |own| own.level);
        let Some(beside) = step(mark).filter(|at| (1..=last).contains(at)) else { continue };
        let own = level_at(mark) + 1;
        let group: Vec<u32> = std::iter::successors(Some(beside), |at| step(*at))
            .take_while(|at| *at >= 1 && level_at(*at) >= own)
            .collect();
        let all_hidden = group.iter().all(hidden);
        let marked: Vec<u32> = group.iter().copied().filter(|at| level_at(*at) == own).collect();
        if !all_hidden || marked.is_empty() {
            continue;
        }
        closed.extend(marked.into_iter().map(|at| (at, ())));
        for at in group {
            if let Some(own) = lines.get_mut(&at) {
                own.hidden = false;
            }
        }
    }
    // Some programs hide the lines of a group and leave out the mark. It is closed all the same.
    for own in 1..=7 {
        let level_at = |at: u32| all.get(&at).map_or(0, |line| line.level);
        let mut group: Vec<u32> = Vec::new();
        let known: Vec<u32> = all.keys().copied().filter(|at| level_at(*at) >= own).collect();
        for (n, at) in known.iter().enumerate() {
            group.push(*at);
            if known.get(n + 1) == Some(&(at + 1)) {
                continue;
            }
            let group = std::mem::take(&mut group);
            let is_open = !group.iter().any(|at| closed.contains_key(at));
            let marked = group.iter().filter(|at| level_at(**at) == own);
            let still = |at: &u32| lines.get(at).is_some_and(|line| line.hidden);
            if is_open && group.iter().all(still) && marked.clone().next().is_some() {
                closed.extend(marked.map(|at| (*at, ())));
                for at in &group {
                    lines.entry(*at).and_modify(|line| line.hidden = false);
                }
            }
        }
    }
    let mut out: Vec<(u32, u32, Line, bool)> = Vec::new();
    for (at, own) in &lines {
        let size = own.size.filter(|size| *size != usual);
        let line = Line { size, closes: false, ..*own };
        let is_closed = closed.contains_key(at);
        if line == Line::default() {
            continue;
        }
        match out.last_mut() {
            Some((_, last, same, shut))
                if *last + 1 == *at && *same == line && *shut == is_closed =>
            {
                *last = *at;
            }
            _ => out.push((*at, *at, line, is_closed)),
        }
    }
    let band = |(first, last, line, collapsed): (u32, u32, Line, bool)| Band {
        range: match first == last {
            true => name(first),
            false => format!("{}:{}", name(first), name(last)),
        },
        size: line.size,
        hidden: line.hidden,
        filtered: false,
        level: (line.level > 0).then_some(line.level),
        collapsed,
        auto: false,
        other: Default::default(),
    };
    out.into_iter().map(band).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xml::tree;

    #[test]
    fn print_areas_and_repeated_rows_come_along() {
        let own = print(
            Some("'A, b''s'!$A$1:$F$20,'A, b''s'!$H$2"),
            Some("'A, b''s'!$A:$B,'A, b''s'!$3:$3"),
            None,
        );
        let own = own.unwrap();
        let areas: Vec<String> = own.areas.iter().map(ToString::to_string).collect();
        assert_eq!(areas, ["A1:F20", "H2"]);
        assert_eq!((own.rows.as_deref(), own.columns.as_deref()), (Some("3:3"), Some("A:B")));
        let frozen = Freeze { rows: 2, cols: 0, other: Default::default() };
        assert!(print(None, Some("Plan!$1:$2"), Some(&frozen)).is_none());
        assert!(print(Some("Plan!#REF!"), None, None).is_none());
        let whole = print(Some("Plan!$A:$F"), None, None).unwrap().areas;
        assert_eq!(whole[0].to_string(), "A1:F1048576");
    }

    #[test]
    fn a_closed_group_opens_again() {
        let line =
            |level: u8, hidden: bool, closes: bool| Line { size: None, hidden, level, closes };
        // Rows 2 to 4 are closed, with the mark on 5. Row 7 is hidden by itself.
        let rows = Lines::from([
            (2, line(1, true, false)),
            (3, line(1, true, false)),
            (4, line(2, true, false)),
            (5, line(0, false, true)),
            (7, line(0, true, false)),
        ]);
        let read = bands(&rows, 24.0, true, MAX_ROWS, |row| row.to_string());
        let read: Vec<_> =
            read.iter().map(|b| (b.range.as_str(), b.level, b.collapsed, b.hidden)).collect();
        let group = [("2:3", Some(1), true, false), ("4", Some(2), false, false)];
        assert_eq!(read, [group[0], group[1], ("7", None, false, true)]);
        // Beside nothing that is hidden, the mark means nothing.
        assert_eq!(bands(&Lines::from([(1, line(0, false, true))]), 24.0, true, 9, col_name), []);
    }

    #[test]
    fn a_hidden_group_is_closed_without_a_mark() {
        let line = |level, hidden| Line { size: None, hidden, level, closes: false };
        let rows = Lines::from([(2, line(1, true)), (3, line(1, true)), (6, line(1, false))]);
        let read = bands(&rows, 24.0, true, MAX_ROWS, |row| row.to_string());
        let read: Vec<_> = read.iter().map(|b| (b.range.as_str(), b.collapsed, b.hidden)).collect();
        assert_eq!(read, [("2:3", true, false), ("6", false, false)]);
    }

    #[test]
    fn a_closed_group_in_another_stays_closed_with_it() {
        let line = |level, hidden, closes| Line { size: None, hidden, level, closes };
        let mut lines: Lines =
            (2..=9).map(|at| (at, line(1 + u8::from(at < 5), true, at == 5))).collect();
        lines.insert(10, line(0, false, true));
        let bands = bands(&lines, USUAL[1], true, MAX_ROWS, |row| row.to_string());
        let read: Vec<_> =
            bands.iter().map(|b| (b.range.as_str(), b.level, b.hidden, b.collapsed)).collect();
        assert_eq!(read, [("2:4", Some(2), false, true), ("5:9", Some(1), false, true)]);
    }

    #[test]
    fn columns_are_measured_in_digits() {
        let cols = tree(r#"<cols><col min="2" max="3" width="10.7109375"/><col min="4" max="16384" width="9.14"/><col min="5" max="5" width="0" hidden="1"/></cols>"#).unwrap();
        let read = columns(Some(&cols), 7.0, Some(64.0));
        let settings = settings(&[], &read, &Lines::new());
        let bands: Vec<_> =
            settings.columns.iter().map(|b| (b.range.as_str(), b.size, b.hidden)).collect();
        assert_eq!(bands, [("B:C", Some(75.0), false), ("E", None, true)]);
    }
}
