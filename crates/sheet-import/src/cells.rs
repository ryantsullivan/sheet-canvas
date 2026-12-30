//! The cells of one sheet.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use sheet_model::cells::{CellLine, Content, Note};
use sheet_model::formula::shift;
use sheet_model::{CellPos, CellRange, CellValue, Date, ErrorCode, MAX_COLS, MAX_ROWS};

use crate::formula::{At, Names, is_outside, typed, typed_in_one};
use crate::layout::{Line, Lines};
use crate::looks::{Colors, Font, Looks, Stand};
use crate::xml::{Node, Piece, Pieces, unescaped};
use crate::{MOST_CELLS, Unreadable};

/// Days between the first day of a workbook that counts from 1904 and that of any other.
pub const FROM_1904: f64 = 1462.0;

/// What the whole file says that a cell needs.
pub struct File<'a> {
    pub texts: &'a [Text],
    pub names: &'a Names,
    /// The names of the workbooks that formulas read, in the order of their numbers.
    pub books: &'a [String],
    pub from_1904: bool,
}

/// A text of the file, and its parts when they say how they look.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Text {
    pub text: String,
    /// Each with its font, or none when it looks as its cell does.
    pub parts: Vec<(String, Option<Font>)>,
}

/// What did not come along, by how many cells it is about.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Left {
    /// Cells that keep the value of a formula on another workbook.
    pub outside: Vec<String>,
    /// Those that have no value either, since nothing calculated the file.
    pub unsaved: Vec<String>,
    /// The first cells of array formulas that were entered in a fixed range.
    pub fixed: Vec<String>,
    pub data_tables: usize,
    pub mixed: usize,
    pub turned: usize,
    pub fonts: usize,
    pub pictures: usize,
}

/// A sheet as its part of the file has it.
#[derive(Debug, Default)]
pub struct Read {
    pub cells: BTreeMap<CellPos, CellLine>,
    pub notes: Vec<Note>,
    /// Cells that must not become part of a run.
    pub alone: BTreeSet<CellPos>,
    pub saved: BTreeMap<CellPos, CellValue>,
    /// What each formula that fills several cells covers.
    pub arrays: Vec<CellRange>,
    /// Cells that would show a number as a day, and hold none now.
    pub days: Vec<CellPos>,
    /// Cells that keep whatever is typed into them as text, and hold no number now.
    pub texts: Vec<CellPos>,
    /// Cells that show TRUE and FALSE as a box to tick.
    pub boxes: BTreeSet<CellPos>,
    pub rows: Lines,
    /// Whether a whole row has a look of its own.
    pub is_row_dressed: bool,
    /// Everything of the sheet but its cells.
    pub parts: Vec<Node>,
    pub left: Left,
}

/// The tables of a sheet by where they are.
pub type Tables = [(CellRange, String)];

/// Reads a text that can have parts of its own look: `<si>`, `<is>` and `<text>`.
pub fn text(node: &Node, colors: &Colors) -> Text {
    let read = |node: &Node| {
        let own = node.child("t").map(|t| unescaped(&t.text).replace("\r\n", "\n"));
        own.unwrap_or_default()
    };
    let start = (read(node), None);
    let runs = node.all("r").map(|run| {
        let font = run.child("rPr").map(|font| Font::read(font, colors));
        (read(run), font)
    });
    let mut parts: Vec<_> =
        std::iter::once(start).chain(runs).filter(|(text, _)| !text.is_empty()).collect();
    let text = parts.iter().map(|(text, _)| text.as_str()).collect();
    if parts.iter().all(|(_, font)| font.is_none()) {
        parts.clear();
    }
    Text { text, parts }
}

pub fn read(
    xml: &str,
    sheet: usize,
    file: &File,
    tables: &Tables,
    looks: &mut Looks,
    count: &mut usize,
) -> Result<Read, Unreadable> {
    let mut out = Read::default();
    let mut pieces = Pieces::new(xml);
    let mut shared: HashMap<u32, (CellPos, String)> = HashMap::new();
    let (mut row, mut col) = (0, 0);
    let mut is_inside = false;
    // The cells that an array formula fills, all but its first.
    let mut filled: Vec<CellRange> = Vec::new();
    while let Some(piece) = pieces.next()? {
        let Piece::Start(node) = piece else { continue };
        match node.name.as_str() {
            "worksheet" | "sheetData" if !is_inside => is_inside = node.name == "sheetData",
            "row" => {
                row = node.whole("r").unwrap_or(row + 1);
                col = 0;
                if row == 0 || row > MAX_ROWS {
                    return Err(Unreadable::Broken(format!("there is no row {row}")));
                }
                let look = node.whole("s").filter(|_| node.is_on("customFormat"));
                out.is_row_dressed |= look.is_some_and(|look| looks.is_seen(look));
                let line = Line::read(&node, height(&node));
                if line != Line::default() {
                    out.rows.insert(row, line);
                }
            }
            "c" => {
                // Cells are not kept as they are, and have a limit of their own.
                let kept = pieces.kept;
                let node = pieces.rest(node)?;
                pieces.kept = kept;
                let next = CellPos::new(row.max(1), col + 1);
                let at = node.attr("r").map_or(Some(next), |r| r.parse().ok());
                let at = at.filter(|at| at.col <= MAX_COLS && at.row <= MAX_ROWS);
                let Some(at) = at else {
                    return Err(Unreadable::Broken("a cell has no place".into()));
                };
                (row, col) = (at.row, at.col);
                *count += 1;
                if *count > MOST_CELLS {
                    return Err(Unreadable::TooManyCells);
                }
                let mut one =
                    One { sheet, file, tables, looks, shared: &mut shared, out: &mut out };
                one.cell(&node, at, &mut filled);
            }
            _ => {
                let node = pieces.rest(node)?;
                out.parts.push(node);
            }
        }
    }
    Ok(out)
}

/// A row's height in pixels, when somebody chose it or its text needs more than a line.
fn height(row: &Node) -> Option<f64> {
    let size = row.number("ht")? / 0.75;
    (row.is_on("customHeight") || size >= 28.0).then_some((size * 100.0).round() / 100.0)
}

struct One<'a, 'b> {
    sheet: usize,
    file: &'a File<'a>,
    tables: &'a Tables,
    looks: &'a mut Looks<'b>,
    shared: &'a mut HashMap<u32, (CellPos, String)>,
    out: &'a mut Read,
}

impl One<'_, '_> {
    fn cell(&mut self, node: &Node, at: CellPos, filled: &mut Vec<CellRange>) {
        let look = node.whole("s").unwrap_or(0);
        let is_day = self.looks.get(look).is_some_and(|look| look.is_day);
        let (value, parts) = self.value(node, is_day);
        // An array formula fills cells that have a value and no formula of their own.
        filled.retain(|range| range.end.row >= at.row);
        let is_filled = filled.iter().any(|range| range.contains(at));
        let formula = node.child("f").filter(|_| !is_filled);
        let content = match formula {
            Some(own) => self.formula(node, own, at, &value, filled),
            None => None,
        };
        let content = match content {
            Some(content) => {
                self.out.saved.extend(value.map(|value| (at, value)));
                content
            }
            None if is_filled => {
                self.out.saved.extend(value.map(|value| (at, value)));
                Content::Blank
            }
            // A picture in a cell, or a kind of value that has more to it, stands as an error.
            None if node.attr("vm").is_some() && matches!(value, Some(CellValue::Error { .. })) => {
                self.out.left.pictures += 1;
                Content::Blank
            }
            None => self.typed(value, is_day),
        };
        let is_other = matches!(content, Content::Blank | Content::Text(_) | Content::Error(_));
        self.out.days.extend((is_day && is_other).then_some(at));
        if matches!(content, Content::Blank | Content::Text(_))
            && self.looks.get(look).is_some_and(|look| look.code == "@")
        {
            self.out.texts.push(at);
        }
        let is_box = self.looks.get(look).is_some_and(|look| look.is_box);
        if is_box && matches!(content, Content::Blank | Content::Bool(_) | Content::Formula(_)) {
            self.out.boxes.insert(at);
        }
        if content == Content::Blank && !self.looks.shows(look) {
            return;
        }
        if let Some(odd) = self.looks.odd.get(look as usize).filter(|_| content != Content::Blank) {
            self.out.left.turned += usize::from(odd.turned);
            self.out.left.fonts += usize::from(odd.other_font);
        }
        let mut line = CellLine::new(content);
        let in_list =
            |(range, _): &(CellRange, String)| range.contains(at) && at.row > range.start.row;
        let stand = Stand { is_filled, in_list: self.tables.iter().any(in_list) };
        if let Content::Text(text) = &mut line.content
            && !parts.is_empty()
        {
            let (words, base, is_whole) = self.looks.words(look, parts);
            self.out.left.mixed += usize::from(!is_whole);
            *text = words;
            self.looks.dress_as(&mut line, look, stand, Some(&base));
        } else {
            self.looks.dress(&mut line, look, stand);
        }
        self.out.cells.insert(at, line);
    }

    /// The value the file has for a cell, and the parts of a text that look different.
    fn value(&self, node: &Node, is_day: bool) -> (Option<CellValue>, Vec<(String, Option<Font>)>) {
        let raw = node.child("v").map(|v| v.text.as_str());
        let kind = node.attr("t").unwrap_or("n");
        let value = match kind {
            "inlineStr" => {
                let own = node.child("is").map(|own| text(own, self.looks.colors()));
                let own = own.unwrap_or_default();
                return (Some(CellValue::Text(own.text)), own.parts);
            }
            "s" => {
                let at = raw.and_then(|raw| raw.trim().parse::<usize>().ok());
                let own = at.and_then(|at| self.file.texts.get(at)).cloned().unwrap_or_default();
                return (Some(CellValue::Text(own.text)), own.parts);
            }
            _ if raw.is_none() => None,
            "str" => raw.map(|raw| CellValue::Text(unescaped(raw).replace("\r\n", "\n"))),
            "b" => raw.map(|raw| CellValue::Bool(crate::xml::is_on(raw))),
            "e" => raw.map(|raw| CellValue::Error {
                error: ErrorCode::parse(raw.trim()).unwrap_or(ErrorCode::Value),
            }),
            // A date as text, which some programs write.
            "d" => raw.map(|raw| {
                let plain = raw.trim().trim_end_matches('Z');
                let plain = plain.split_once('.').map_or(plain, |(whole, _)| whole);
                let day = plain.strip_suffix("T00:00:00").unwrap_or(plain).parse::<Date>();
                day.map_or_else(
                    |_| CellValue::Text(raw.into()),
                    |day| CellValue::Number(day.serial()),
                )
            }),
            _ => raw.and_then(|raw| raw.trim().parse().ok()).map(|n: f64| {
                let moved = self.file.from_1904 && is_day && kind == "n";
                CellValue::number(if moved { n + FROM_1904 } else { n })
            }),
        };
        (value, Vec::new())
    }

    /// What a person would have typed for a value.
    fn typed(&self, value: Option<CellValue>, is_day: bool) -> Content {
        match value {
            None | Some(CellValue::Blank) => Content::Blank,
            Some(CellValue::Text(text)) => Content::Text(text.into()),
            Some(CellValue::Bool(is)) => Content::Bool(is),
            Some(CellValue::Error { error }) => Content::Error(error),
            Some(CellValue::Number(n)) => {
                let day =
                    Date::from_serial(n).filter(|day| is_day && (day.serial() - n).abs() < 1e-8);
                day.map_or(Content::Number(n), Content::Date)
            }
        }
    }

    /// The formula of a cell, or none when it keeps its value.
    fn formula(
        &mut self,
        node: &Node,
        own: &Node,
        at: CellPos,
        value: &Option<CellValue>,
        filled: &mut Vec<CellRange>,
    ) -> Option<Content> {
        let around = |at: CellPos| {
            let found = self.tables.iter().find(|(range, _)| range.contains(at));
            found.map(|(_, name)| name.as_str())
        };
        let place = |array: bool| At { sheet: Some(self.sheet), table: around(at), array };
        let range = own.attr("ref").and_then(|range| range.parse::<CellRange>().ok());
        let stored = own.text.trim();
        let stored = match own.attr("t") {
            Some("dataTable") => {
                self.out.left.data_tables += 1;
                return None;
            }
            Some("array") => {
                // Every cell keeps its value when nothing here can fill them.
                if is_outside(stored) {
                    return self.outside(stored, at, value);
                }
                if stored.is_empty() {
                    return None;
                }
                if let Some(range) = range.filter(|range| range.start != range.end) {
                    filled.push(range);
                    self.out.arrays.push(range);
                }
                self.out.alone.insert(at);
                // Today's Excel marks the formulas that fill as many cells as they give.
                let is_fixed = node.attr("cm").is_none();
                let is_one = range.is_none_or(|range| range.start == range.end);
                self.out.left.fixed.extend((is_fixed && !is_one).then(|| at.to_string()));
                let typed = if is_fixed && is_one { typed_in_one } else { typed };
                return Some(Content::Formula(typed(stored, place(true), self.file.names)));
            }
            Some("shared") if stored.is_empty() => {
                let (from, text) = own.whole("si").and_then(|si| self.shared.get(&si))?;
                let by = |to: u32, from: u32| i64::from(to) - i64::from(from);
                let moved = shift(&format!("={text}"), by(at.row, from.row), by(at.col, from.col));
                moved.trim_start_matches('=').to_string()
            }
            kind => {
                if let (Some("shared"), Some(si)) = (kind, own.whole("si")) {
                    self.shared.insert(si, (at, stored.to_string()));
                }
                stored.to_string()
            }
        };
        if stored.is_empty() {
            return None;
        }
        if is_outside(&stored) {
            return self.outside(&stored, at, value);
        }
        // A formula that today's Excel stored as one that can fill cells works on whole ranges.
        let array = node.attr("cm").is_some();
        Some(Content::Formula(typed(&stored, place(array), self.file.names)))
    }

    /// Keeps the value of a formula on another workbook, and what the formula was in a note above it.
    fn outside(&mut self, stored: &str, at: CellPos, value: &Option<CellValue>) -> Option<Content> {
        let mut formula = stored.to_string();
        for (i, name) in self.file.books.iter().enumerate() {
            formula = formula.replace(&format!("[{}]", i + 1), &format!("[{name}]"));
        }
        let formula = formula.replace(['\n', '\r'], " ");
        self.out.notes.push(Note { before: Some(at), text: format!("# In Excel: ={formula}") });
        let left = &mut self.out.left;
        let list = if value.is_some() { &mut left.outside } else { &mut left.unsaved };
        list.push(at.to_string());
        None
    }
}
