//! A picture of a range as the sheet shows it, for Claude's `look` and for other canvases.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt::Write;
use std::ops::Range;

use serde_json::Value;
use sheet_chart::Frame;
use sheet_kit::Theme;
use sheet_model::address::{MAX_COLS, MAX_ROWS, col_name, col_number};
use sheet_model::calc::closed_groups;
use sheet_model::cells::{CellLine, Content};
use sheet_model::files::{IconSet, Place};
use sheet_model::style::{Align, Edge, Line, Rgb, Role, Vertical};
use sheet_model::{CellPos, CellRange, CellStyle, CellValue, Color, Words, words};

use crate::chart;
use crate::marks::{Icon, Mark};
use crate::session::{Session, lines};
use crate::sparks::{Drawn, Shape};
use crate::{
    tables, tall,
    target::{self, Target},
};

/// The size of a column and a row that nobody sized, in CSS pixels.
pub const COLUMN: f64 = 96.0;
pub const ROW: f64 = 24.0;

pub(crate) const PAD: f64 = 6.0;
/// How much closer together the digits of a number are drawn before it shows as #.
const NARROWEST: f64 = 0.8;
/// The strips with the column letters and the row numbers.
const TOP: f64 = 22.0;
const SIDE: f64 = 44.0;
/// The room that a rule's icon takes from the text.
pub(crate) const ICON_ROOM: f64 = 18.0;
/// How far the color of a choice goes on beside its words, and the side of a checkbox. The page's are in
/// `grid/src/marks.ts`.
pub(crate) const PILL: f64 = 7.0;
pub(crate) const CHECK: f64 = 14.0;
/// The widest that a column becomes for its words.
const WIDEST: f64 = 480.0;
/// The contrast that text needs to read well.
const READS: f64 = 4.5;

pub struct Picture {
    pub svg: String,
    pub width: f64,
    pub height: f64,
    /// The cells that fit, from the top left of the range.
    pub range: CellRange,
    /// Numbers too wide for their column, shown as `###`.
    pub narrow: Vec<CellPos>,
    /// Plain numbers shown with fewer digits, to fit their column.
    pub rounded: Vec<CellPos>,
    /// Cells whose text is cut, because it needs a wider column or a higher row.
    pub cut: Vec<CellPos>,
    /// The charts that lie over these cells, each with what a reader should know about it.
    pub charts: Vec<(String, Vec<String>)>,
    /// Those of them whose place is too small for their words.
    pub bare: Vec<String>,
}

/// How a picture is made.
pub struct Options<'a> {
    pub theme: Theme,
    pub most_width: f64,
    pub most_height: f64,
    /// The width of a text in pixels, given whether it is bold and its size in pixels.
    pub measure: &'a dyn Fn(&str, bool, f64) -> f64,
}

/// The sizes of a sheet's columns and rows, from its settings.
pub(crate) struct Sizes {
    columns: Vec<(u32, u32, f64)>,
    rows: Vec<(u32, u32, f64)>,
    /// The rows with a height of their own, and those that are hidden.
    fixed: Vec<(u32, u32)>,
}

impl Sizes {
    /// With the rows that grow with their text.
    pub(crate) fn of(session: &Session, sheet: &str) -> Self {
        let mut sizes = Self::set(session.files().parts.get(&format!("sheets/{sheet}.json")));
        let grown = tall::grown(session, sheet, &sizes);
        // First, as they lie in groups that say nothing of a height.
        sizes.rows.splice(0..0, grown);
        sizes
    }

    /// Only those that somebody set.
    pub(crate) fn set(settings: Option<&Value>) -> Self {
        let read = |key: &str, default: f64, number: &dyn Fn(&str) -> Option<u32>| {
            let list = settings.and_then(|s| s.get(key)).and_then(Value::as_array);
            let lines = list.into_iter().flatten().filter_map(|band| lines(band, number));
            // First, as the first that covers a line counts.
            let shut = closed_groups(&lines.collect::<Vec<_>>());
            let shut = shut.into_iter().map(|(a, b)| (a, b, 0.0));
            let bands = list.into_iter().flatten().filter_map(|band| {
                let range = band.get("range")?.as_str()?;
                let (a, b) = range.split_once(':').unwrap_or((range, range));
                let is = |key: &str| band.get(key) == Some(&Value::Bool(true));
                let hidden = is("hidden") || is("filtered");
                let size = band.get("size").and_then(Value::as_f64).unwrap_or(default);
                Some((number(a)?, number(b)?, if hidden { 0.0 } else { size }))
            });
            shut.chain(bands).collect()
        };
        let list = settings.and_then(|s| s.get("rows")).and_then(Value::as_array);
        let own = list.into_iter().flatten().filter(|band| tall::has_own(band));
        let mut fixed: Vec<(u32, u32)> = own.filter_map(tall::rows_of).collect();
        let bands = list.into_iter().flatten();
        let lines = bands.filter_map(|band| lines(band, &|text| text.parse().ok()));
        fixed.extend(closed_groups(&lines.collect::<Vec<_>>()));
        Self {
            fixed,
            columns: read("columns", COLUMN, &col_number),
            rows: read("rows", ROW, &|text| text.parse().ok()),
        }
    }

    fn find(bands: &[(u32, u32, f64)], at: u32, default: f64) -> f64 {
        let band = bands.iter().find(|(a, b, _)| (*a..=*b).contains(&at));
        band.map_or(default, |(_, _, size)| *size)
    }

    /// Whether a row keeps its height, whatever is in it.
    pub(crate) fn has_height(&self, row: u32) -> bool {
        self.fixed.iter().any(|(a, b)| (*a..=*b).contains(&row))
    }

    pub(crate) fn column(&self, col: u32) -> f64 {
        Self::find(&self.columns, col, COLUMN)
    }

    pub(crate) fn row(&self, row: u32) -> f64 {
        Self::find(&self.rows, row, ROW)
    }
}

/// Where each column or row starts, and where the last one ends, for as many as fit. One always fits.
fn edges(from: u32, to: u32, start: f64, most: f64, size: impl Fn(u32) -> f64) -> Vec<f64> {
    let mut out = vec![start];
    let mut at = start;
    for i in from..=to {
        at += size(i);
        if at > most && out.len() > 1 {
            break;
        }
        out.push(at);
    }
    out
}

pub(crate) fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c if c.is_control() => out.push(' '),
            // XML has no way to write these.
            '\u{fffe}' | '\u{ffff}' => {}
            c => out.push(c),
        }
    }
    out
}

/// The kit's font for an SVG. In quotes, as a name with a word like `3` is not read without them.
pub(crate) fn family(session: &Session) -> String {
    let name = session.kit().font.family.replace(['\'', '\\'], "");
    format!("'{}', sans-serif", escape(&name))
}

/// The size of plain text in the grid, `FONT_SIZE` in `grid/src/theme.ts`.
pub(crate) const GRID_SIZE: f64 = 13.0;

/// Breaks a text into lines that fit, between words where it can.
pub(crate) fn wrap(text: &str, room: f64, measure: impl Fn(&str) -> f64) -> Vec<String> {
    let lines = wrap_at(text, room, |part| measure(&text[part]));
    lines.into_iter().map(|part| text[part].to_string()).collect()
}

/// The same, as the places of the lines in the text, for one whose words are not all as wide.
fn wrap_at(text: &str, room: f64, measure: impl Fn(Range<usize>) -> f64) -> Vec<Range<usize>> {
    let trimmed = |from: usize, to: usize| from..from + text[from..to].trim_end().len();
    let mut out = Vec::new();
    let mut at = 0;
    for paragraph in text.split('\n') {
        let mut start = at;
        for word in paragraph.split_inclusive(' ') {
            if at > start && measure(trimmed(start, at + word.len())) > room {
                out.push(trimmed(start, at));
                start = at;
            }
            for c in word.chars() {
                // A word wider than the cell breaks anywhere.
                if at > start && c != ' ' && measure(start..at + c.len_utf8()) > room {
                    out.push(start..at);
                    start = at;
                }
                at += c.len_utf8();
            }
        }
        out.push(trimmed(start, at));
        at += 1;
    }
    out
}

/// Words that look like this on top of the text around them.
fn span(text: &str, own: &CellStyle, color: Option<Rgb>) -> String {
    let mut look = String::new();
    if let Some(color) = color {
        let _ = write!(look, " fill=\"{color}\"");
    }
    if own.bold == Some(true) {
        look.push_str(" font-weight=\"700\"");
    }
    if own.italic == Some(true) {
        look.push_str(" font-style=\"italic\"");
    }
    if let Some(lines) = decoration(own) {
        let _ = write!(look, " text-decoration=\"{lines}\"");
    }
    match look.is_empty() {
        true => escape(text),
        false => format!("<tspan{look}>{}</tspan>", escape(text)),
    }
}

/// The lines under and through text, as SVG names them.
fn decoration(style: &CellStyle) -> Option<&'static str> {
    match (style.underline == Some(true), style.strike == Some(true)) {
        (true, true) => Some("underline line-through"),
        (true, false) => Some("underline"),
        (false, true) => Some("line-through"),
        (false, false) => None,
    }
}

/// The runs of a text that lie in a part of it, each with its place in the text.
fn runs_in<'a>(
    words: &'a Words,
    part: &Range<usize>,
) -> impl Iterator<Item = (Range<usize>, &'a words::Mark)> {
    let (from, to) = (part.start, part.end);
    let mut end = 0;
    let runs = words.runs().map(move |(text, mark)| {
        let start = end;
        end += text.len();
        (start.max(from)..end.min(to), mark)
    });
    runs.filter(|(at, _)| at.start < at.end)
}

/// The charts that float on a sheet, by their ids.
pub(crate) fn placed(session: &Session, sheet: &str) -> Vec<(String, Place)> {
    let parts = session.files().parts.iter();
    let charts = parts.filter_map(|(path, file)| {
        let id = path.strip_prefix("charts/")?.strip_suffix(".json")?;
        let place: Place = serde_json::from_value(file.get("place")?.clone()).ok()?;
        (place.sheet == sheet).then(|| (id.to_string(), place))
    });
    charts.collect()
}

/// How far one column or row starts from another, below zero when it comes before.
fn distance(from: u32, to: u32, size: impl Fn(u32) -> f64) -> f64 {
    let sum = |a: u32, b: u32| (a..b).map(&size).sum::<f64>();
    if from <= to { sum(from, to) } else { -sum(to, from) }
}

/// The cells that a floating chart hides.
pub(crate) fn under(session: &Session, place: &Place) -> CellRange {
    let sizes = Sizes::of(session, &place.sheet);
    let last = |from: u32, most: u32, room: f64, size: &dyn Fn(u32) -> f64| {
        let mut left = room;
        let mut at = from;
        while at < most {
            left -= size(at);
            if left <= 0.0 {
                break;
            }
            at += 1;
        }
        at
    };
    let row = last(place.cell.row, MAX_ROWS, place.height, &|row| sizes.row(row));
    let col = last(place.cell.col, MAX_COLS, place.width, &|col| sizes.column(col));
    CellRange::new(place.cell, CellPos::new(row, col))
}

/// Whether `text`, which found `at`, names its whole sheet.
pub fn is_whole(session: &Session, at: &Target, text: &str) -> bool {
    let named = match target::split(text.trim()) {
        Some((Some(name), "")) => name.to_lowercase(),
        _ => text.trim().to_lowercase(),
    };
    named == session.sheet_name(&at.sheet).to_lowercase() || named == at.sheet
}

/// The sheet whose dashboard `text` means, if any. A cell, a name or a table goes before a sheet that
/// is called the same, unless the text goes with a tile, which only a dashboard has.
pub fn board_meant(session: &Session, text: &str, with_tile: bool) -> Option<String> {
    let text = text.trim();
    let name = match target::split(text) {
        Some((Some(name), "")) => name,
        _ => text.to_string(),
    };
    let sheet = target::sheet(session, &name).ok();
    let sheet = sheet.filter(|sheet| crate::board::has(session, sheet));
    match target::resolve(session, text) {
        Ok(at) if with_tile => sheet.or(Some(at.sheet)),
        Ok(_) if goes_first(session, text) => None,
        _ => sheet,
    }
}

/// Whether `text` is a cell, a name or a table, which go before a sheet that is called the same.
pub fn goes_first(session: &Session, text: &str) -> bool {
    let lower = text.to_lowercase();
    target::range(text).is_some()
        || !matches!(target::named(session, text), Ok(None))
        || session.named_tables().iter().any(|table| table.name.to_lowercase() == lower)
}

/// What `text` found, for a page of something else: whole columns and rows end where the sheet or
/// their last chart does, and a whole sheet reaches over its charts.
pub fn with_ends(session: &Session, mut at: Target, text: &str) -> Target {
    if is_whole(session, &at, text) && !goes_first(session, text.trim()) {
        return with_charts(session, at, text);
    }
    let (from, to) = (at.range.start, at.range.end);
    let (down, across) = (to.row - from.row + 1 == MAX_ROWS, to.col - from.col + 1 == MAX_COLS);
    if !down && !across {
        return at;
    }
    let charts = placed(session, &at.sheet).into_iter().map(|(_, place)| under(session, &place));
    let charts = charts.filter(|own| at.range.contains(own.start) && at.range.contains(own.end));
    let used = session.used(&at.sheet);
    let end = used
        .into_iter()
        .chain(charts)
        .fold(from, |end, own| CellPos::new(end.row.max(own.end.row), end.col.max(own.end.col)));
    let row = if down { end.row } else { to.row };
    let col = if across { end.col } else { to.col };
    at.range = CellRange::new(from, CellPos::new(row, col));
    at
}

/// What `text` found, over the sheet's charts as well when it names a whole sheet.
pub fn with_charts(session: &Session, mut at: Target, text: &str) -> Target {
    if is_whole(session, &at, text) {
        for (_, place) in placed(session, &at.sheet) {
            let end = under(session, &place).end;
            let (row, col) = (at.range.end.row.max(end.row), at.range.end.col.max(end.col));
            at.range = CellRange::new(at.range.start, CellPos::new(row, col));
        }
    }
    at
}

struct Rect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

/// A range with its column letters, row numbers and gridlines, as the page shows it.
pub fn picture(session: &Session, at: &Target, options: &Options) -> Picture {
    draw(session, at, options, None).0
}

/// Only the cells of a range and the charts over them, for a page of something else. Like Excel on
/// paper, it leaves out the gridlines. Nobody can widen a column there, so one that cuts a number or
/// a label is drawn as wide as it needs.
pub fn cells(session: &Session, at: &Target, options: &Options) -> Picture {
    let on = |widths: &BTreeMap<u32, f64>| {
        draw(session, at, options, Some(Paper { widths, cut: false }))
    };
    let (picture, needs) = on(&BTreeMap::new());
    if needs.is_empty() { picture } else { on(&needs).0 }
}

/// How wide the columns of a range have to be to cut nothing, for those too narrow.
pub(crate) fn needs(session: &Session, at: &Target, options: &Options) -> BTreeMap<u32, f64> {
    let widths = BTreeMap::new();
    draw(session, at, options, Some(Paper { widths: &widths, cut: false })).1
}

/// Only the cells of a range, on a page of a printed sheet: a chart that goes on is on the next one too.
pub(crate) fn page(
    session: &Session,
    at: &Target,
    options: &Options,
    widths: &BTreeMap<u32, f64>,
) -> Picture {
    draw(session, at, options, Some(Paper { widths, cut: true })).0
}

/// How cells are drawn away from their sheet.
#[derive(Clone, Copy)]
struct Paper<'a> {
    /// Columns that have to be at least this wide.
    widths: &'a BTreeMap<u32, f64>,
    /// Whether a chart shows that lies only partly over the cells.
    cut: bool,
}

/// The picture, and how wide the columns have to be that cut something. Without `paper` it has the
/// strips and the gridlines of a sheet.
fn draw(
    session: &Session,
    at: &Target,
    options: &Options,
    paper: Option<Paper>,
) -> (Picture, BTreeMap<u32, f64>) {
    let strips = paper.is_none();
    let (side, top) = if strips { (SIDE, TOP) } else { (0.0, 0.0) };
    let mut needs = BTreeMap::new();
    let kit = session.kit();
    let theme = options.theme;
    let token = |name: &str| kit.color(theme, &Color::token(name)).unwrap_or(Rgb(128, 128, 128));
    let paint = |color: &Color| kit.color(theme, color);
    let settings = session.files().parts.get(&format!("sheets/{}.json", at.sheet));
    let sizes = Sizes::of(session, &at.sheet);
    let (start, end) = (at.range.start, at.range.end);
    let column = |col: u32| {
        let wide = paper.and_then(|paper| paper.widths.get(&col)).copied().unwrap_or_default();
        match sizes.column(col) {
            // A hidden one stays hidden, whatever it lies under.
            own if own <= 0.0 => own,
            own => own.max(wide),
        }
    };
    // The column that makes room for a cell: of merged ones the last that shows.
    let grows = |area: CellRange| {
        let mut cols = (area.start.col..=area.end.col).rev();
        cols.find(|col| column(*col) > 0.0).unwrap_or(area.end.col)
    };
    let xs = edges(start.col, end.col, side, options.most_width, column);
    let ys = edges(start.row, end.row, top, options.most_height, |row| sizes.row(row));
    let last = CellPos::new(start.row + ys.len() as u32 - 2, start.col + xs.len() as u32 - 2);
    let range = CellRange::new(start, last);
    let (width, height) = (xs[xs.len() - 1] + 1.0, ys[ys.len() - 1] + 1.0);
    let rect = |range: CellRange| {
        let (x, y) = (
            xs[(range.start.col - start.col) as usize],
            ys[(range.start.row - start.row) as usize],
        );
        let right = xs[(range.end.col - start.col) as usize + 1];
        let bottom = ys[(range.end.row - start.row) as usize + 1];
        Rect { x, y, w: right - x, h: bottom - y }
    };

    // Merged cells draw as the one at their top left.
    let merges = settings.and_then(|s| s.get("merges")).and_then(Value::as_array);
    let mut parted: Vec<CellRange> = Vec::new();
    let merges: Vec<CellRange> = merges
        .into_iter()
        .flatten()
        .filter_map(|m| target::range(m.as_str()?))
        .filter_map(|m| match range.contains(m.start) && range.contains(m.end) {
            true => Some(m),
            // The part that is on this page. Its first cell holds the words, wherever that is.
            false if paper.is_some_and(|paper| paper.cut) && m.overlaps(&range) => {
                if !range.contains(m.start) {
                    parted.push(m);
                }
                let (a, b) = (m.start, m.end);
                Some(CellRange::new(
                    CellPos::new(a.row.max(start.row), a.col.max(start.col)),
                    CellPos::new(b.row.min(last.row), b.col.min(last.col)),
                ))
            }
            false => None,
        })
        .collect();
    let merged = |pos: CellPos| merges.iter().find(|m| m.contains(pos)).copied();

    let family = family(session);
    let mut out = String::new();
    let _ = write!(
        out,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" \
         viewBox=\"0 0 {width} {height}\" font-family=\"{family}\">\
         <rect width=\"{width}\" height=\"{height}\" fill=\"{}\"/>\
         <path d=\"M0 0H{width}V{top}H{side}V{height}H0Z\" fill=\"{}\"/>",
        token("surface"),
        token("surface-sunken"),
    );
    let mut lines = String::new();
    let gridlines = settings.and_then(|s| s.get("gridlines")) != Some(&Value::Bool(false));
    let gridlines = gridlines && strips;
    let (across, down) = if gridlines { (width, height) } else { (side, top) };
    for x in &xs {
        let _ = write!(lines, "M{} 0V{down}", x + 0.5);
    }
    for y in &ys {
        let _ = write!(lines, "M0 {}H{across}", y + 0.5);
    }
    let _ = write!(out, "<path d=\"{lines}\" stroke=\"{}\" fill=\"none\"/>", token("border"));

    let mut borders = String::new();
    let mut texts = String::new();
    let mut narrow = Vec::new();
    let mut rounded = Vec::new();
    let mut cut = Vec::new();
    let mut clip = 0;
    let mut cells = session.held(&at.sheet, range);
    // Rules colour empty cells too, and so do tables.
    let rules = session.marks(&at.sheet, range);
    let mut parts = tables::parts(session, &at.sheet, range);
    for m in &parted {
        // It looks as on the page where it begins.
        if let Some(line) = session.cells(&at.sheet).get(&m.start) {
            let here = CellPos::new(m.start.row.max(start.row), m.start.col.max(start.col));
            cells.insert(here, Cow::Owned(CellLine { content: Content::Blank, ..line.clone() }));
        }
    }
    parts.retain(|pos, part| *part != "row" || cells.contains_key(pos));
    for pos in rules.keys().chain(parts.keys()) {
        cells.entry(*pos).or_insert_with(|| Cow::Owned(CellLine::new(Content::Blank)));
    }
    let plain = Mark::default();
    for (&pos, line) in &cells {
        let mark = rules.get(&pos).unwrap_or(&plain);
        let area = match merged(pos) {
            Some(area) if area.start != pos => continue,
            Some(area) => area,
            None => CellRange::cell(pos),
        };
        let r = rect(area);
        if r.w <= 0.0 || r.h <= 0.0 {
            continue;
        }
        let value = session.value(&at.sheet, pos);
        let mut style = session.look(line, &value);
        if let Some(part) = parts.remove(&pos) {
            if matches!(part, "band" | "row") {
                style = session.in_list(line, style);
            }
            style = session.table_style(part).with(&style);
        }
        if let Some(over) = &mark.style {
            style = style.with(over);
        }
        let scale = mark
            .scale
            .as_ref()
            .and_then(|scale| Some(blend(paint(&scale.from)?, paint(&scale.to)?, scale.part)));
        let fill = scale.or_else(|| style.fill.as_ref().and_then(paint));
        if let Some(fill) = fill {
            let _ = write!(
                out,
                "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"{fill}\"/>",
                r.x,
                r.y,
                r.w + 1.0,
                r.h + 1.0
            );
        } else if area.start != area.end {
            let _ = write!(
                out,
                "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"{}\"/>",
                r.x + 1.0,
                r.y + 1.0,
                r.w - 1.0,
                r.h - 1.0,
                token("surface")
            );
        }
        let shown = session.shown(&at.sheet, pos);
        let own = style.color.as_ref().and_then(paint).unwrap_or_else(|| token("text"));
        let mut text_color = match (&value, shown.color) {
            (CellValue::Error { .. }, _) => token("danger"),
            (_, Some(color)) => color,
            _ => own,
        };
        // Neither may suit the theme's own text: a fill that a rule mixed, or one that is the same in both
        // themes.
        let fixed = match (&style.fill, &style.color) {
            (_, Some(Color::Fixed(_))) => None,
            (Some(Color::Fixed(rgb)), _) => Some(*rgb),
            _ => None,
        };
        let read_on = |fill: Rgb, color: Rgb| {
            let others = [color, token("text"), token("surface")];
            let best =
                others.into_iter().max_by(|a, b| contrast(*a, fill).total_cmp(&contrast(*b, fill)));
            best.filter(|_| contrast(color, fill) < READS).unwrap_or(color)
        };
        if let Some(fill) = scale.or(fixed) {
            text_color = read_on(fill, text_color);
        }
        // Words that somebody made dark blue would hardly show on a dark surface.
        let is_own = matches!(style.fill, Some(Color::Fixed(_))) || scale.is_some();
        let lit = |color: Rgb, named: &Option<Color>| match (theme, named) {
            (Theme::Dark, Some(Color::Fixed(_))) if !is_own => {
                lighter(color, fill.unwrap_or(token("surface")), token("text"))
            }
            _ => color,
        };
        text_color = lit(text_color, &style.color);
        if let Some((bar, color)) =
            mark.bar.as_ref().and_then(|bar| Some((bar, paint(&bar.color)?)))
        {
            let wide = r.w - 4.0;
            let _ = write!(
                out,
                "<rect x=\"{:.1}\" y=\"{}\" width=\"{:.1}\" height=\"{}\" fill=\"{}\"/>",
                r.x + 2.0 + wide * bar.from,
                r.y + 3.0,
                (wide * (bar.to - bar.from)).max(1.0),
                (r.h - 5.0).max(1.0),
                bar_under(color, text_color, fill.unwrap_or_else(|| token("surface")))
            );
        }
        edges_of(&mut borders, &style, &r, |edge: &Edge| {
            edge.color.as_ref().and_then(paint).unwrap_or(own)
        });

        if let Some(spark) = &mark.spark {
            // The number of a bar is not written over it.
            let area = [r.x, r.y, r.w, r.h];
            draw_spark(&mut texts, spark, area, &paint, token("border-strong"));
            continue;
        }
        if let Some(on) = mark.check {
            draw_check(&mut texts, on, r.x + r.w / 2.0, r.y + r.h / 2.0, &token);
            continue;
        }
        if shown.text.is_empty() && mark.icon.is_none() {
            continue;
        }
        let bold = style.bold == Some(true);
        let size = (style.size.unwrap_or(kit.font.size) * 4.0 / 3.0 * 10.0).round() / 10.0;
        let align = match style.align {
            Some(Align::Left | Align::Fill | Align::Justify) => Align::Left,
            Some(align) => align,
            None => match value {
                CellValue::Number(_) => Align::Right,
                CellValue::Text(_) | CellValue::Blank => Align::Left,
                _ => Align::Center,
            },
        };
        let indent = f64::from(style.indent.unwrap_or(0)) * 9.0;
        // The icon is on the left, and the text keeps clear of it.
        let beside = if mark.icon.is_some() { ICON_ROOM } else { 0.0 };
        let pill = mark.pill.map(|hue| hue.on(token("surface")));
        if pill.is_some() {
            text_color = token("text");
        }
        // The color goes on a little on both sides of the words.
        let around = if pill.is_some() { PILL } else { 0.0 };
        let room = r.w - PAD * 2.0 - indent - beside - around * 2.0;
        let mut text = shown.text;
        // Words with a look of their own, unless a format shows something else than the text.
        let words = match &line.content {
            Content::Text(words) if words.is_marked() && **words == *text => Some(words),
            _ => None,
        };
        let mut wide = match words {
            Some(words) => runs_in(words, &(0..text.len()))
                .map(|(at, mark)| (options.measure)(&text[at], bold || mark.bold, size))
                .sum(),
            None => (options.measure)(&text, bold, size),
        };
        // Less space beside a number, and its digits a little closer together, before it shows as #.
        let most = r.w - 2.0 - indent - beside;
        let is_tight = |wide: f64| wide > room && wide * NARROWEST <= most;
        if wide > most && matches!(value, CellValue::Number(_)) {
            if !is_tight(wide) {
                let col = grows(area);
                need(&mut needs, col, r.w - column(col), wide + r.w - room, f64::INFINITY);
            }
            // A plain number is rounded to fit, as the grid does.
            let fits = |text: &String| (options.measure)(text, bold, size) <= room;
            let line = session.cells(&at.sheet).get(&pos);
            if let Some(shorter) = session.shorter(line, &value).into_iter().find(fits) {
                text = shorter;
                rounded.push(pos);
                wide = (options.measure)(&text, bold, size);
            }
        }
        let is_tight = is_tight(wide) && matches!(value, CellValue::Number(_));
        let mut clip_to = None;
        let mut wrapped = Vec::new();
        // In a row of one line there is nothing to wrap to, so the words run on as without it.
        // Counted as the grid does, so that both cut the same text.
        let pixels = style
            .size
            .map_or(GRID_SIZE, |points| (points / kit.font.size * GRID_SIZE * 2.0).round() / 2.0);
        let tall = (pixels * 1.4).round();
        let lines = ((r.h - 4.0) / tall).floor() as usize;
        if style.wrap == Some(true) && lines > 1 && !matches!(value, CellValue::Number(_)) {
            wrapped = wrap_at(&text, room, |part| match words {
                Some(words) => runs_in(words, &part)
                    .map(|(at, mark)| (options.measure)(&text[at], bold || mark.bold, size))
                    .sum(),
                None => (options.measure)(&text[part], bold, size),
            });
            if wrapped.len() > lines || room < size {
                clip_to = Some(r.w);
                cut.push(pos);
                wrapped.truncate(lines);
            }
        } else if wide > room && !text.is_empty() && !is_tight {
            if matches!(value, CellValue::Number(_)) {
                // Part of a number would read as another number.
                let hash = (options.measure)("#", bold, size).max(1.0);
                text = "#".repeat((room / hash).floor().max(1.0) as usize);
                narrow.push(pos);
            } else {
                // Text runs on over empty cells to its right.
                let mut right = area.end.col;
                let mut space = room;
                let empty = |col: u32| {
                    let next = CellPos::new(pos.row, col);
                    let is_box = rules.get(&next).is_some_and(|mark| mark.check.is_some());
                    merged(next).is_none()
                        && !is_box
                        && session.value(&at.sheet, next) == CellValue::Blank
                };
                let runs = align == Align::Left
                    && pill.is_none()
                    && matches!(value, CellValue::Text(_))
                    && area.start == area.end;
                while runs && space < wide && right < last.col && empty(right + 1) {
                    right += 1;
                    space += column(right);
                }
                // At the edge of the picture the words may still run on.
                let on = runs && right == last.col && empty(right + 1);
                if space < wide {
                    let col = grows(area);
                    need(&mut needs, col, r.w - column(col), wide + r.w - room, WIDEST);
                }
                // Nobody can look further on another canvas's page.
                if space < wide && !(on && strips) {
                    cut.push(pos);
                }
                let to = xs[(right - start.col) as usize + 1];
                clip_to = Some(to - r.x);
            }
        }
        if wrapped.len() < 2 {
            wrapped.clear();
            wrapped.push(0..text.len());
        }
        // Text too long for its cell shows its beginning.
        let align = if clip_to.is_some() && wrapped.len() == 1 { Align::Left } else { align };
        let pad = if is_tight { 1.0 } else { PAD + around };
        let (x, anchor) = match align {
            Align::Right => (r.x + r.w - pad - indent, "end"),
            Align::Center => (r.x + (r.w + beside) / 2.0, "middle"),
            _ => (r.x + pad + beside + indent, "start"),
        };
        let below = (wrapped.len() - 1) as f64 * tall;
        let y = match style.vertical {
            Some(Vertical::Top) => r.y + size + 2.0,
            Some(Vertical::Bottom) => r.y + r.h - size * 0.35 - 2.0 - below,
            _ => r.y + r.h / 2.0 + size * 0.36 - below / 2.0,
        };
        // Lines that do not fit show from the first one.
        let y = if wrapped.len() > 1 { y.max(r.y + size + 2.0) } else { y };
        if let Some(icon) = mark.icon.filter(|_| r.w > 12.0) {
            draw_icon(&mut texts, icon, r.x + PAD, y - size * 0.36 - 6.0, &token);
        }
        if let Some(fill) = pill {
            let of = |line: &Range<usize>| match words {
                Some(words) => runs_in(words, line)
                    .map(|(at, mark)| (options.measure)(&text[at], bold || mark.bold, size))
                    .sum(),
                None => (options.measure)(&text[line.clone()], bold, size),
            };
            let long = wrapped.iter().map(of).fold(0.0, f64::max).min(room.max(0.0));
            let left = match anchor {
                "end" => x - long,
                "middle" => x - long / 2.0,
                _ => x,
            };
            let high = (tall * wrapped.len() as f64 + 2.0).min(r.h - 2.0);
            let over = (y - size * 0.36 - tall / 2.0 - 1.0).max(r.y + 1.5);
            let _ = write!(
                texts,
                "<rect x=\"{:.1}\" y=\"{over:.1}\" width=\"{:.1}\" height=\"{high:.1}\" \
                 rx=\"{:.1}\" fill=\"{fill}\"/>",
                left - PILL,
                long + PILL * 2.0,
                (high / 2.0).min(10.0)
            );
        }
        let mut look =
            format!("font-size=\"{size}\" fill=\"{text_color}\" text-anchor=\"{anchor}\"");
        if is_tight && wide > most {
            let _ = write!(look, " textLength=\"{most:.1}\" lengthAdjust=\"spacingAndGlyphs\"");
        }
        if bold {
            look.push_str(" font-weight=\"700\"");
        }
        if style.italic == Some(true) {
            look.push_str(" font-style=\"italic\"");
        }
        if let Some(lines) = decoration(&style) {
            let _ = write!(look, " text-decoration=\"{lines}\"");
        }
        if let Some(w) = clip_to {
            clip += 1;
            let _ = write!(
                texts,
                "<clipPath id=\"c{clip}\"><rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\"/></clipPath>",
                r.x,
                r.y,
                w - 1.0,
                r.h
            );
            let _ = write!(look, " clip-path=\"url(#c{clip})\"");
        }
        for (at, part) in wrapped.iter().enumerate() {
            let y = y + at as f64 * tall;
            let line = match words {
                Some(words) => runs_in(words, part)
                    .map(|(at, mark)| {
                        let own = mark.style();
                        let color = own.color.as_ref().and_then(paint).map(|color| {
                            let on = scale.or(match (&style.fill, &own.color) {
                                (Some(Color::Fixed(rgb)), Some(Color::Token(_))) => Some(*rgb),
                                _ => None,
                            });
                            lit(on.map_or(color, |on| read_on(on, color)), &own.color)
                        });
                        span(&text[at], &own, color)
                    })
                    .collect(),
                None => escape(&text[part.clone()]),
            };
            let _ = write!(
                texts,
                "<text x=\"{x:.1}\" y=\"{y:.1}\" xml:space=\"preserve\" {look}>{line}</text>"
            );
        }
    }
    out.push_str(&borders);
    out.push_str(&texts);
    let mut charts = Vec::new();
    let mut bare = Vec::new();
    let (wide, high) = (width - side, height - top);
    // One pixel less, which is the last line's: a chart that starts there lies beside these cells.
    let (right, bottom) = (wide - 1.0, high - 1.0);
    // Its own frame, so that a chart ends where the cells end.
    let _ = write!(
        out,
        "<svg x=\"{side}\" y=\"{top}\" width=\"{wide}\" height=\"{high}\" \
         viewBox=\"0 0 {wide} {high}\">"
    );
    for (id, place) in placed(session, &at.sheet) {
        let x = distance(start.col, place.cell.col, column);
        let y = distance(start.row, place.cell.row, |row| sizes.row(row));
        if x >= right || y >= bottom || x + place.width <= 0.0 || y + place.height <= 0.0 {
            continue;
        }
        // On another canvas's page, half a chart would say nothing.
        let ends = (x + place.width, y + place.height);
        if paper.is_some_and(|paper| !paper.cut)
            && (x < 0.0 || y < 0.0 || ends.0 > wide || ends.1 > high)
        {
            continue;
        }
        let frame = Frame { width: place.width, height: place.height, whole: true };
        let _ = write!(
            out,
            "<rect x=\"{x}\" y=\"{y}\" width=\"{}\" height=\"{}\" rx=\"6\" fill=\"{}\" \
             stroke=\"{}\"/>",
            place.width,
            place.height,
            token("surface"),
            token("border")
        );
        let notes = match chart::picture(session, &id, theme, frame) {
            Ok(drawing) => {
                let drawn = drawing.svg.replacen("<svg", &format!("<svg x=\"{x}\" y=\"{y}\""), 1);
                out.push_str(&drawn);
                let (wide, high) = (place.width + 0.5, place.height + 0.5);
                if drawing.bare || drawing.width > wide || drawing.height > high {
                    bare.push(id.clone());
                }
                drawing.notes
            }
            Err(why) => vec![why.0],
        };
        charts.push((id, notes));
    }
    out.push_str("</svg>");

    let heading = |x: f64, y: f64, text: &str| {
        format!(
            "<text x=\"{x:.1}\" y=\"{y:.1}\" font-size=\"11\" text-anchor=\"middle\">{text}</text>"
        )
    };
    if !strips {
        out.push_str("</svg>");
        return (
            Picture { svg: out, width, height, range, narrow, rounded, cut, charts, bare },
            needs,
        );
    }
    let _ = write!(out, "<g fill=\"{}\">", token("text-muted"));
    for (col, x) in (start.col..).zip(xs.windows(2)).filter(|(_, x)| x[1] - x[0] > 8.0) {
        out.push_str(&heading((x[0] + x[1]) / 2.0, 15.0, &col_name(col)));
    }
    for (row, y) in (start.row..).zip(ys.windows(2)).filter(|(_, y)| y[1] - y[0] > 8.0) {
        out.push_str(&heading(side / 2.0, (y[0] + y[1]) / 2.0 + 4.0, &row.to_string()));
    }
    out.push_str("</g></svg>");
    (Picture { svg: out, width, height, range, narrow, rounded, cut, charts, bare }, needs)
}

/// Notes how wide a column has to be for a cell, which has the `others` as well when it is merged.
fn need(needs: &mut BTreeMap<u32, f64>, col: u32, others: f64, wide: f64, most: f64) {
    let need = needs.entry(col).or_insert(0.0);
    // A little more, as each renderer measures text its own way.
    *need = need.max(((wide + 4.0).min(most) - others).ceil());
}

/// The cells of a range as they read, when that says all that [`cells`] draws: a table with a header
/// row, no charts over it, no merged cells and nothing that rules colour. Hidden rows and columns are
/// left out. A page of something else can then make a table of its own from it.
pub fn words(session: &Session, at: &Target) -> Option<Vec<Vec<String>>> {
    let settings = session.files().parts.get(&format!("sheets/{}.json", at.sheet));
    let range = at.range;
    let merges = settings.and_then(|s| s.get("merges")).and_then(Value::as_array);
    let merges = merges.into_iter().flatten().filter_map(|m| target::range(m.as_str()?));
    let marked = session.marks(&at.sheet, range);
    if merges.into_iter().any(|m| m.overlaps(&range))
        || marked.values().any(|mark| *mark != Mark::default())
    {
        return None;
    }
    let (cols, rows) = seen(session, at);
    if !has_header(session, at, &cols, *rows.first()?) {
        return None;
    }
    let text = |row: u32, col: &u32| session.shown(&at.sheet, CellPos::new(row, *col)).text;
    let rows: Vec<Vec<String>> =
        rows.iter().map(|row| cols.iter().map(|col| text(*row, col)).collect()).collect();
    (rows.len() > 1).then_some(rows)
}

/// The columns and the rows of a range that are not hidden.
pub(crate) fn seen(session: &Session, at: &Target) -> (Vec<u32>, Vec<u32>) {
    let sizes = Sizes::of(session, &at.sheet);
    let range = at.range;
    let cols = (range.start.col..=range.end.col).filter(|col| sizes.column(*col) > 0.0);
    let rows = (range.start.row..=range.end.row).filter(|row| sizes.row(*row) > 0.0);
    (cols.collect(), rows.collect())
}

/// Whether the `first` row of a range names its columns. Only what says that it is a header is one: a
/// list of names begins with words as well.
pub(crate) fn has_header(session: &Session, at: &Target, cols: &[u32], first: u32) -> bool {
    let range = at.range;
    let of_table = session.named_tables().iter().any(|table| {
        let own = table.at.range;
        table.at.sheet == at.sheet
            && own.start.row == first
            && own.start.col <= range.start.col
            && own.end.col >= range.end.col
    });
    let row =
        CellRange::new(CellPos::new(first, range.start.col), CellPos::new(first, range.end.col));
    let lines = session.held(&at.sheet, row);
    let is_header = |col: &u32| {
        lines.get(&CellPos::new(first, *col)).is_some_and(|line| line.role == Some(Role::Header))
    };
    let blank = |col: &u32| session.value(&at.sheet, CellPos::new(first, *col)) == CellValue::Blank;
    of_table || cols.iter().any(is_header) && cols.iter().all(|c| is_header(c) || blank(c))
}

/// The colour some way from one to another.
fn blend(a: Rgb, b: Rgb, part: f64) -> Rgb {
    a.toward(b, part)
}

/// As much of the text's usual colour in one that somebody chose as it takes to read well.
fn lighter(own: Rgb, surface: Rgb, text: Rgb) -> Rgb {
    let mixed = (0..10).map(|part| blend(own, text, f64::from(part) / 10.0));
    mixed.into_iter().find(|color| contrast(*color, surface) >= READS).unwrap_or(text)
}

/// How well one colour reads on another, from 1 to 21, as WCAG counts it.
fn contrast(a: Rgb, b: Rgb) -> f64 {
    let light = |Rgb(r, g, b): Rgb| {
        let part = |v: u8| match f64::from(v) / 255.0 {
            s if s <= 0.03928 => s / 12.92,
            s => ((s + 0.055) / 1.055).powf(2.4),
        };
        0.2126 * part(r) + 0.7152 * part(g) + 0.0722 * part(b)
    };
    let (a, b) = (light(a), light(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// A bar's colour, as much of it as lets the text over it read well.
fn bar_under(color: Rgb, text: Rgb, surface: Rgb) -> Rgb {
    let mixed = [0.0, 0.25, 0.5, 0.7].map(|part| blend(color, surface, part));
    let fits = mixed.into_iter().find(|mixed| contrast(*mixed, text) >= READS);
    fits.unwrap_or_else(|| blend(color, surface, 0.8))
}

/// The small chart of a cell. `sparkShapes` in `grid/src/marks.ts` draws the same.
pub(crate) fn draw_spark(
    out: &mut String,
    spark: &Drawn,
    [x, y, w, h]: [f64; 4],
    paint: &dyn Fn(&Color) -> Option<Rgb>,
    axis: Rgb,
) {
    let (left, top) = (x + 5.0, y + 4.0);
    let (wide, high) = (w - 9.0, h - 7.0);
    if wide < 4.0 || high < 4.0 {
        return;
    }
    let own = paint(&spark.color).unwrap_or(axis);
    let y = |value: f64| top + high * (1.0 - value);
    let count = spark.values.len();
    let marked: BTreeMap<usize, Rgb> =
        spark.marks.iter().map(|(at, color)| (*at, paint(color).unwrap_or(own))).collect();
    let base = |out: &mut String| {
        if spark.axis {
            let y = y(spark.base);
            let _ = write!(out, "<path d=\"M{left:.1} {y:.1}h{wide:.1}\" stroke=\"{axis}\"/>");
        }
    };
    match spark.kind {
        Shape::Bar => {
            let thick = high.min(8.0);
            let (y, round) = (top + (high - thick) / 2.0, thick / 2.0);
            let full = wide * spark.values.first().copied().flatten().unwrap_or(0.0);
            for (wide, strength) in
                [(wide, 0.16), (if full > 0.0 { full.max(thick) } else { 0.0 }, 1.0)]
            {
                if wide > 0.0 {
                    let _ = write!(
                        out,
                        "<rect x=\"{left:.1}\" y=\"{y:.1}\" width=\"{wide:.1}\" height=\"{thick:.1}\" \
                         rx=\"{round:.1}\" fill=\"{own}\" fill-opacity=\"{strength}\"/>"
                    );
                }
            }
        }
        Shape::Columns => {
            let band = wide / count as f64;
            let gap = if band >= 4.0 {
                1.0
            } else if band >= 2.0 {
                0.5
            } else {
                0.0
            };
            // A few columns do not fill a wide cell with blocks.
            let each = (band - gap).min(14.0);
            for (at, value) in spark.values.iter().enumerate() {
                let Some(value) = value.filter(|value| *value != spark.base) else { continue };
                let x = left + band * (at as f64 + 0.5) - each / 2.0;
                let tall = (high * (value - spark.base).abs()).max(1.0);
                let y = if value > spark.base { y(spark.base) - tall } else { y(spark.base) };
                let color = marked.get(&at).copied().unwrap_or(own);
                let _ = write!(
                    out,
                    "<rect x=\"{x:.1}\" y=\"{y:.1}\" width=\"{each:.1}\" height=\"{tall:.1}\" fill=\"{color}\"/>"
                );
            }
            base(out);
        }
        Shape::Line => {
            base(out);
            let x = |at: usize| match count {
                1 => left + wide / 2.0,
                _ => left + wide * at as f64 / (count - 1) as f64,
            };
            let mut path = String::new();
            let mut alone = Vec::new();
            for (at, value) in spark.values.iter().enumerate() {
                let Some(value) = value else { continue };
                let before = at > 0 && spark.values[at - 1].is_some();
                let after = spark.values.get(at + 1).copied().flatten().is_some();
                let _ =
                    write!(path, "{}{:.1} {:.1}", if before { 'L' } else { 'M' }, x(at), y(*value));
                if !before && !after && !marked.contains_key(&at) {
                    alone.push(at);
                }
            }
            let _ = write!(
                out,
                "<path d=\"{path}\" fill=\"none\" stroke=\"{own}\" stroke-width=\"{}\" \
                 stroke-linejoin=\"round\" stroke-linecap=\"round\"/>",
                spark.width
            );
            let dots = alone.into_iter().map(|at| (at, own));
            for (at, color) in dots.chain(marked) {
                let Some(value) = spark.values[at] else { continue };
                let size = (spark.width / 2.0 + 1.25).max(1.5);
                let _ = write!(
                    out,
                    "<circle cx=\"{:.1}\" cy=\"{:.1}\" r=\"{size}\" fill=\"{color}\"/>",
                    x(at),
                    y(value)
                );
            }
        }
    }
}

/// A checkbox around a place, as `drawCheck` in `grid/src/marks.ts` draws it.
fn draw_check(out: &mut String, on: bool, x: f64, y: f64, token: &dyn Fn(&str) -> Rgb) {
    let (x, y) = ((x - CHECK / 2.0).round(), (y - CHECK / 2.0).round());
    let _ = match on {
        true => write!(
            out,
            "<rect x=\"{x}\" y=\"{y}\" width=\"{CHECK}\" height=\"{CHECK}\" rx=\"3\" fill=\"{}\"/>\
             <path transform=\"translate({x} {y})\" d=\"M3.5 7.3L6 9.8L10.7 4.6\" fill=\"none\" \
             stroke=\"{}\" stroke-width=\"1.8\"/>",
            token("accent"),
            token("on-accent")
        ),
        false => write!(
            out,
            "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"2.5\" fill=\"{}\" \
             stroke=\"{}\"/>",
            x + 0.5,
            y + 0.5,
            CHECK - 1.0,
            CHECK - 1.0,
            token("surface"),
            token("text-muted")
        ),
    };
}

/// An icon of a rule on a square of 12. `grid/src/marks.ts` has the same pictures.
fn draw_icon(out: &mut String, icon: Icon, x: f64, y: f64, token: &dyn Fn(&str) -> Rgb) {
    const UP: &str = "M6 1L11 6.5H8V11H4V6.5H1Z";
    const RISING: &str = "M11 1V8L8.6 5.6L4 10.2L1.8 8L6.4 3.4L4 1Z";
    const LEVEL: &str = "M11 6L5.5 11V8H1V4H5.5V1Z";
    const FALLING: &str = "M11 11H4L6.4 8.6L1.8 4L4 1.8L8.6 6.4L11 4Z";
    const DOWN: &str = "M6 11L1 5.5H4V1H8V5.5H11Z";
    const CIRCLE: &str = "M6 1A5 5 0 0 1 6 11A5 5 0 0 1 6 1Z";
    const TRIANGLE: &str = "M6 1L11.5 11H0.5Z";
    const DIAMOND: &str = "M6 0.5L11.5 6L6 11.5L0.5 6Z";
    const FLAG: &str = "M2 1H3.2V1.6H11L8.8 4.6L11 7.6H3.2V11.5H2Z";
    let shapes: &[&str] = match icon.set {
        IconSet::Arrows3 => &[DOWN, LEVEL, UP],
        IconSet::Arrows5 => &[DOWN, FALLING, LEVEL, RISING, UP],
        IconSet::Lights3 => &[CIRCLE; 3],
        IconSet::Signs3 => &[DIAMOND, TRIANGLE, CIRCLE],
        IconSet::Flags3 => &[FLAG; 3],
        IconSet::Ratings5 => {
            for i in 0..4_u8 {
                let color = token(if i < icon.at { "accent" } else { "border-strong" });
                let step = f64::from(i);
                let (x, y, high) = (x + step * 3.0, y + 8.0 - step * 2.5, 3.5 + step * 2.5);
                let _ = write!(
                    out,
                    "<rect x=\"{x:.1}\" y=\"{y:.1}\" width=\"2\" height=\"{high}\" fill=\"{color}\"/>"
                );
            }
            return;
        }
    };
    let color = match usize::from(icon.at) {
        0 => "danger",
        at if at + 1 >= shapes.len() => "success",
        _ => "warning",
    };
    let shape = shapes.get(usize::from(icon.at)).unwrap_or(&CIRCLE);
    let _ = write!(
        out,
        "<path transform=\"translate({x:.1} {y:.1})\" d=\"{shape}\" fill=\"{}\"/>",
        token(color)
    );
}

fn edges_of(out: &mut String, style: &CellStyle, r: &Rect, color: impl Fn(&Edge) -> Rgb) {
    let Some(border) = &style.border else { return };
    let (left, top, right, bottom) = (r.x + 0.5, r.y + 0.5, r.x + r.w + 0.5, r.y + r.h + 0.5);
    for (edge, path) in [
        (&border.top, format!("M{left} {top}H{right}")),
        (&border.right, format!("M{right} {top}V{bottom}")),
        (&border.bottom, format!("M{left} {bottom}H{right}")),
        (&border.left, format!("M{left} {top}V{bottom}")),
    ] {
        let Some(edge) = edge else { continue };
        let (width, dash) = match edge.line {
            Line::Thin => (1, ""),
            Line::Medium => (2, ""),
            Line::Thick | Line::Double => (3, ""),
            Line::Dashed => (1, " stroke-dasharray=\"4 3\""),
            Line::Dotted => (1, " stroke-dasharray=\"1 2\""),
        };
        let _ = write!(
            out,
            "<path d=\"{path}\" stroke=\"{}\" stroke-width=\"{width}\"{dash} fill=\"none\"/>",
            color(edge)
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::tests::{files, open};
    use serde_json::json;

    fn draw(cells: &str, settings: Value, range: &str, most: f64) -> Picture {
        let mut files = files(
            &[("plan", &format!("# sheet: Plan\n{cells}"))],
            json!({"sheets": [{"id": "plan"}]}),
        );
        files.parts.insert("sheets/plan.json".into(), settings);
        let styles = json!({"version": 1, "formats": {"nothing": ";;;"},
            "styles": {"wrapped": {"wrap": true}}});
        files.parts.insert("styles.json".into(), styles);
        let (_, session) = open(&files);
        let at = target::resolve(&session, range).unwrap();
        let measure = |text: &str, _: bool, size: f64| text.chars().count() as f64 * size * 0.6;
        picture(
            &session,
            &at,
            &Options {
                theme: Theme::Light,
                most_width: most,
                most_height: most,
                measure: &measure,
            },
        )
    }

    #[test]
    fn rules_color_cells_and_draw_bars_and_icons() {
        let cells = "A1 -20\nA2 0\nA3 60\nB1 -20\nB2 0\nB3 60\nC1 -20\nC2 0\nC3 60\n";
        let rules = json!({"conditional": [
            {"range": "A1:A3", "rule": "dataBar", "color": "accent"},
            {"range": "B1:B4", "rule": "colorScale", "stops": [{"at": "min", "color": "#a1312b"}, {"at": "max", "color": "surface"}]},
            {"range": "C1:C3", "rule": "icons", "set": "arrows3"},
            {"range": "D1:D3", "rule": "icons", "set": "ratings5"}
        ]});
        let out = draw(&format!("{cells}D1 1\nD2 2\nD3 3\n"), rules, "A1:D4", 900.0).svg;
        // The text turns light where the fill is dark, and stays as it is elsewhere.
        assert!(out.contains("fill=\"#a1312b\"/>"));
        assert!(out.contains("fill=\"#ffffff\" text-anchor=\"end\">-20"));
        assert_eq!(out.matches("text-anchor=\"end\">60").count(), 3);
        // A bar for each number but zero, on both sides of it.
        assert!(out.contains("width=\"23.0\"") && out.contains("width=\"69.0\""));
        assert_eq!(out.matches("<path transform").count(), 3);
        if let Ok(path) = std::env::var("KEEP_SVG") {
            std::fs::write(path, out).unwrap();
        }
    }

    #[test]
    fn an_icon_shows_where_the_format_hides_the_number() {
        let rules = json!({"conditional": [{"range": "A1:A2", "rule": "icons", "set": "arrows3"}]});
        let hidden = draw("A1 1  fmt:nothing\nA2 5  fmt:nothing\n", rules, "A1:A2", 900.0).svg;
        assert_eq!(hidden.matches("<path transform").count(), 2);
    }

    #[test]
    fn a_plain_number_is_rounded_to_fit_and_never_to_nothing() {
        let sizes = json!({"columns": [{"range": "A", "size": 60}, {"range": "B", "size": 24}]});
        let out = draw("A1 0.666666666\nA2 1234567890\nB1 0.004\n", sizes, "A1:B2", 900.0);
        assert!(out.svg.contains(">0.6667<") && out.svg.contains(">1E+09<"), "{}", out.svg);
        assert_eq!(out.narrow, [CellPos::new(1, 2)]);
        assert_eq!(out.rounded, [CellPos::new(1, 1), CellPos::new(2, 1)]);
    }

    #[test]
    fn a_number_that_does_not_fit_is_never_cut() {
        let sheet = "A1 123456789  fmt:currency2\nB1 \"A long sentence < that runs on\"\nC1 1\n";
        let out = draw(sheet, json!({"columns": [{"range": "A", "size": 60}]}), "A1:D2", 900.0);
        assert_eq!(out.narrow, [CellPos::new(1, 1)]);
        assert!(!out.svg.contains("$123"));
        assert!(out.svg.contains("&lt; that") && out.svg.contains("clip-path"));
        assert_eq!(
            (out.width, out.height),
            (SIDE + 60.0 + 3.0 * COLUMN + 1.0, TOP + 2.0 * ROW + 1.0)
        );
    }

    #[test]
    fn cut_text_is_named() {
        let sheet = "A1 \"A long sentence runs on\"\nA2 \"A long sentence is cut\"\nB2 1\n\
                     A3 \"A long title in one line\"  style:wrapped\nA4 \"Some words on more than two lines\"  style:wrapped\n\
                     A5 \"Two short words\"  style:wrapped\n";
        let rows = json!([{"range": "3", "size": 24}, {"range": "4:5", "size": 44}]);
        let out = draw(sheet, json!({"version": 1, "rows": rows}), "A1:B5", 900.0);
        assert_eq!(out.cut, ["A2", "A4"].map(|at| at.parse::<CellPos>().unwrap()));
        assert!(out.svg.contains("A long title in one line"));
        // A row holds a second line from the same height on as in the grid.
        for (height, cut) in [(39, 0), (40, 1)] {
            let rows = json!({"version": 1, "rows": [{"range": "1", "size": height}]});
            let words = "A1 \"Some words on more than two lines\"  style:wrapped\n";
            assert_eq!(draw(words, rows, "A1:C1", 900.0).cut.len(), cut, "{height}");
        }
        // A merged cell keeps its words to itself.
        let merged = json!({"version": 1, "merges": ["A1:B1"]});
        let out =
            draw("A1 \"A long title that is wider than two columns\"\n", merged, "A1:B5", 900.0);
        assert_eq!(out.cut, [CellPos::new(1, 1)]);
        // What runs on past the edge of the picture may have room there.
        assert!(draw("A1 \"A long sentence runs on\"\n", json!({}), "A1:A1", 900.0).cut.is_empty());
    }

    #[test]
    fn words_are_drawn_with_their_own_look() {
        let sheet = "A1 md\"**Late** & [invoice](https://tea.example) ~~no~~ [x]{danger}\"\nC1 1\n\
                     A2 md\"one **two** three\"  style:w\n";
        let settings =
            json!({"columns": [{"range": "A", "size": 60}], "rows": [{"range": "2", "size": 60}]});
        let out = draw(sheet, settings, "A1:C2", 900.0).svg;
        assert!(
            out.contains("<tspan font-weight=\"700\">Late</tspan> &amp; <tspan fill=\"#"),
            "{out}"
        );
        assert!(out.contains("text-decoration=\"underline\">invoice</tspan> "), "{out}");
        assert!(out.contains("<tspan text-decoration=\"line-through\">no</tspan>"), "{out}");
    }

    #[test]
    fn lines_break_in_the_middle_of_a_run() {
        let words = Words::from_markdown("one **two three** four").unwrap();
        let lines = wrap_at(&words, 8.0, |part| part.len() as f64);
        let drawn = lines.iter().map(|part| {
            let runs = runs_in(&words, part);
            runs.map(|(at, mark)| (&words[at], mark.bold)).collect::<Vec<_>>()
        });
        assert_eq!(
            drawn.collect::<Vec<_>>(),
            [vec![("one ", false), ("two", true)], vec![("three", true)], vec![("four", false)]]
        );
    }

    #[test]
    fn a_large_range_is_cut_to_what_fits() {
        let out = draw("A1 1\n", json!({}), "A1:Z100", 400.0);
        assert_eq!(out.range.to_string(), "A1:C15");
        let hidden = draw(
            "A1 1\nB1 2\n",
            json!({"columns": [{"range": "A", "level": 1, "collapsed": true}]}),
            "A1:B1",
            400.0,
        );
        assert!(!hidden.svg.contains(">1</text><text x=\"44"));
        assert!(hidden.svg.contains(">2</text>"));
    }

    #[test]
    fn wrapped_text_breaks_between_words() {
        let measure = |text: &str| text.chars().count() as f64;
        assert_eq!(wrap("Revenue per bike", 8.0, measure), ["Revenue", "per bike"]);
        assert_eq!(wrap("Incomprehensible\nx", 6.0, measure), ["Incomp", "rehens", "ible", "x"]);
        assert_eq!(wrap("a b", 0.0, measure), ["a", "b"]);
    }
}
