//! What the writer takes: a workbook with every value already calculated, and with roles, formats
//! and kit colours already resolved. Colours are `0xRRGGBB`.

use std::collections::BTreeMap;

use sheet_model::files::{Aggregate, Comparison, IconSet};
use sheet_model::spark::{Empty, SparkKind};
pub use sheet_model::style::{Align, Line, Vertical};
use sheet_model::{CellPos, CellRange, CellValue};

#[derive(Debug, Clone, Default)]
pub struct Book {
    /// The document title in the file's properties.
    pub title: Option<String>,
    /// Kept in the file's properties, so that an import can tell which export it was.
    pub mark: Option<String>,
    /// The font and size in points of cells without a style of their own. Excel measures column
    /// widths in it.
    pub font: Option<(String, f64)>,
    /// Width of the columns and height of the rows that no [`Band`] sizes, in pixels. Excel's own
    /// when `None`.
    pub column_width: Option<f64>,
    pub row_height: Option<f64>,
    /// Office's own when `None`.
    pub theme: Option<Theme>,
    pub chart_look: ChartLook,
    pub sheets: Vec<Sheet>,
    pub names: Vec<Name>,
}

/// The colours a person finds in Excel's menus.
#[derive(Debug, Clone, PartialEq)]
pub struct Theme {
    pub name: String,
    /// Dark 1, light 1, dark 2, light 2, six accents, links and followed links.
    pub colors: [u32; 12],
}

/// How every chart looks where the chart itself does not say. Excel's own way when `None`.
#[derive(Debug, Clone, PartialEq)]
pub struct ChartLook {
    pub font: Option<String>,
    /// Text size in points, and its colour.
    pub size: f64,
    pub text: Option<u32>,
    pub title_size: f64,
    pub title_bold: bool,
    pub title_color: Option<u32>,
    /// The line of the category axis.
    pub axis: Option<u32>,
    /// No gridlines when `None`.
    pub gridlines: Option<u32>,
    /// In points.
    pub line_width: f64,
    /// The gap between groups of columns, as a percentage of a column's width.
    pub gap: u16,
}

impl Default for ChartLook {
    fn default() -> Self {
        Self {
            font: None,
            size: 10.0,
            text: None,
            title_size: 14.0,
            title_bold: true,
            title_color: None,
            axis: None,
            // Light enough to sit behind the data.
            gridlines: Some(0xD9DDE1),
            line_width: 2.25,
            gap: 150,
        }
    }
}

/// What of a sheet goes on paper.
#[derive(Debug, Clone, Default)]
pub struct Print {
    /// All of the sheet when there are none.
    pub areas: Vec<CellRange>,
    /// The first and the last row, and the same for columns, that every page begins with.
    pub rows: Option<(u32, u32)>,
    pub cols: Option<(u32, u32)>,
}

/// A named range, or a named constant or formula.
#[derive(Debug, Clone)]
pub struct Name {
    pub name: String,
    /// What it stands for, with absolute addresses: `=Inputs!$C$4`.
    pub refers_to: String,
    /// The name of the sheet it is limited to; the whole workbook when `None`.
    pub sheet: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Sheet {
    pub name: String,
    pub hidden: bool,
    pub cells: BTreeMap<CellPos, Cell>,
    pub columns: Vec<Band>,
    pub rows: Vec<Band>,
    /// Ranges shown as one cell, with the content and style of their first. The others keep their
    /// content, which formulas can read.
    pub merges: Vec<CellRange>,
    pub validation: Vec<Validation>,
    /// Where two set the same thing for a cell, the first in the list wins.
    pub conditional: Vec<Conditional>,
    /// The first cell that scrolls: rows above it and columns left of it stay in place.
    pub freeze: Option<CellPos>,
    /// What goes on paper: the areas, then the rows and the columns that every page begins with.
    pub print: Print,
    pub hide_gridlines: bool,
    pub tables: Vec<Table>,
    pub charts: Vec<Chart>,
    pub pivots: Vec<PivotTable>,
    pub sparks: Vec<Sparks>,
    pub bars: Vec<Bar>,
    /// What Excel's Scenario Manager lists for the sheet.
    pub scenarios: Vec<Scenario>,
}

/// Small charts in cells beside each other, which look the same.
#[derive(Debug, Clone)]
pub struct Sparks {
    /// Each with the sheet and the cells it draws: one row or one column, beside those of the cell before.
    pub cells: Vec<(CellPos, String, CellRange)>,
    /// Never a bar.
    pub kind: SparkKind,
    pub color: u32,
    pub negative: Option<u32>,
    pub high: Option<u32>,
    pub low: Option<u32>,
    pub first: Option<u32>,
    pub last: Option<u32>,
    pub markers: Option<u32>,
    /// Of a line, in points.
    pub width: f64,
    pub min: End,
    pub max: End,
    pub empty: Empty,
    /// A line at zero.
    pub axis: bool,
    pub right_to_left: bool,
    /// Whether hidden cells are drawn.
    pub show_hidden: bool,
}

/// Where the scale of a small chart ends.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum End {
    /// At its own least or largest number.
    Own,
    /// At that of all the charts that go together.
    Shared,
    Number(f64),
}

/// Cells that show how large their number is, and not the number.
#[derive(Debug, Clone)]
pub struct Bar {
    pub range: CellRange,
    pub color: u32,
    pub full: Full,
}

/// What fills a bar.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Full {
    Number(f64),
    /// The largest number in these cells of the same sheet.
    Cells(CellRange),
}

/// Values that Excel types into some cells of one sheet when a person picks it.
#[derive(Debug, Clone)]
pub struct Scenario {
    /// Like no other of the sheet.
    pub name: String,
    pub note: Option<String>,
    /// Up to 32 cells, which hold no formula, and a number, a text or a yes or no for each.
    pub inputs: Vec<(CellPos, CellValue)>,
}

/// Neighbouring columns or rows that look the same, counted from one.
#[derive(Debug, Clone, Default)]
pub struct Band {
    pub first: u32,
    pub last: u32,
    /// In pixels.
    pub size: Option<f64>,
    pub hidden: bool,
    /// The outline level, up to 7. Zero is outside any outline.
    pub level: u8,
    /// Closes the outline group at this level, which hides what is in it.
    pub collapsed: bool,
}

/// What the cells of a range accept. Formulas are written for its first cell.
#[derive(Debug, Clone)]
pub struct Validation {
    pub range: CellRange,
    pub rule: ValidationRule,
    /// Shown when an entry is refused.
    pub message: Option<String>,
    pub allow_blank: bool,
}

#[derive(Debug, Clone)]
pub enum ValidationRule {
    /// One of these texts, none of which may hold a comma.
    List(Vec<String>),
    /// One of the cells that a formula such as `=Inputs!$A$2:$A$9` stands for.
    Source(String),
    Integer(Comparison),
    Decimal(Comparison),
    /// Dates are day numbers, as in a cell.
    Date(Comparison),
    TextLength(Comparison),
    Formula(String),
}

/// How the cells of a range look when a rule holds. Formulas are written for its first cell.
#[derive(Debug, Clone)]
pub struct Conditional {
    pub range: CellRange,
    pub rule: ConditionalRule,
}

/// Excel keeps no font, text size or alignment in a style that depends on a rule.
#[derive(Debug, Clone)]
pub enum ConditionalRule {
    Cell(Comparison, Style),
    Formula(String, Style),
    /// Two or three stops, from low to high.
    ColorScale(Vec<(ScaleAt, u32)>),
    DataBar(u32),
    Icons {
        set: IconSet,
        reverse: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ScaleAt {
    Lowest,
    Highest,
    Number(f64),
    Percentile(f64),
}

#[derive(Debug, Clone, Default)]
pub struct Cell {
    /// The typed value, or the value the engine calculated for `formula`.
    pub value: CellValue,
    /// The formula as Excel shows it in English, starting with `=`.
    pub formula: Option<String>,
    /// Set when the formula's result fills more cells than its own, or it is a fixed array formula.
    /// The writer finds by itself the formulas that work on arrays and end in one cell, such as
    /// `=SUM(A1:A3*B1:B3)`.
    pub array: Option<ArrayFormula>,
    pub style: Style,
    /// The pieces of a text whose words do not all look the same, which make up `value`, each with
    /// its font as a whole.
    pub words: Vec<(String, Style)>,
    /// Where the cell leads, as the workbook files write it.
    pub link: Option<String>,
    /// One thread, as Excel has one for a cell: a comment and the answers to it.
    pub comments: Vec<Comment>,
}

/// What somebody wrote on a cell.
#[derive(Debug, Clone)]
pub struct Comment {
    pub author: String,
    pub text: String,
    /// In UTC, such as `2026-12-22T09:30:00Z`.
    pub at: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArrayFormula {
    /// The cells the result fills, starting at the formula's own cell. The other cells hold their
    /// calculated values, without a formula.
    pub range: CellRange,
    /// Spills on its own, rather than filling a fixed range entered with Ctrl+Shift+Enter.
    pub dynamic: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Style {
    /// An Excel number format, such as `#,##0.0`. General when `None`.
    pub number_format: Option<String>,
    pub font: Option<String>,
    pub size: Option<f64>,
    pub color: Option<u32>,
    pub fill: Option<u32>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub wrap: bool,
    pub indent: u8,
    pub align: Option<Align>,
    pub vertical: Option<Vertical>,
    pub border: Border,
    /// Shows TRUE and FALSE as a box to tick, in the versions of Excel that have one.
    pub checkbox: bool,
}

/// The lines around a cell, each with its colour.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Border {
    pub top: Option<(Line, u32)>,
    pub right: Option<(Line, u32)>,
    pub bottom: Option<(Line, u32)>,
    pub left: Option<(Line, u32)>,
}

/// A structured table over cells of the sheet. Its calculated columns and totals are read from
/// those cells.
#[derive(Debug, Clone)]
pub struct Table {
    pub name: String,
    /// The whole table: a header row, the data, and the totals row if it has one.
    pub range: CellRange,
    /// The column names in order, which must match the header cells.
    pub columns: Vec<String>,
    pub totals: bool,
    pub banded: bool,
    /// The columns, from 0, whose menu chooses the rows that show. The rows that it hides say so
    /// themselves.
    pub filters: Vec<(u32, Filter)>,
}

/// What the menu of a table's column has chosen, in the ways that Excel can store it.
#[derive(Debug, Clone, PartialEq)]
pub enum Filter {
    /// The rows with any of these values, as the cells show them. Days are chosen by their date.
    Values { texts: Vec<String>, days: Vec<(u32, u32, u32)>, blank: bool },
    /// One comparison, or two of which both or either must hold. The operator is by Excel's name.
    Compare { both: bool, with: Vec<(&'static str, String)> },
}

impl Sheet {
    /// Whether a cell holds a number, or another fixed value but text, in the totals row of a table. Excel
    /// repairs a table with such a cell, so it is written as a formula: `=42`.
    pub fn is_fixed_total(&self, at: CellPos) -> bool {
        self.cells.get(&at).is_some_and(|cell| {
            cell.formula.is_none() && !matches!(cell.value, CellValue::Blank | CellValue::Text(_))
        }) && (self.tables.iter())
            .any(|table| table.totals && at.row == table.range.end.row && table.range.contains(at))
    }
}

/// An Excel PivotTable over a table of the workbook. The cells of its range hold what it shows, and Excel
/// works them out again when it opens the file.
#[derive(Debug, Clone)]
pub struct PivotTable {
    /// Like no other of the workbook.
    pub name: String,
    /// The name of a table.
    pub source: String,
    /// From its header row to its last. With `across`, the row above it is Excel's own, for the captions of
    /// the value and of the columns.
    pub range: CellRange,
    pub rows: Vec<PivotLabel>,
    /// What its columns are for, when there is one value.
    pub across: Option<PivotLabel>,
    pub values: Vec<PivotShown>,
    pub totals: bool,
    /// The value that its rows are sorted by, and whether from the highest.
    pub sort: Option<(usize, bool)>,
}

impl PivotTable {
    /// The cells it covers in Excel, with the row of captions that column groups bring along.
    pub fn excel_range(&self) -> CellRange {
        let CellRange { start, end } = self.range;
        let up = u32::from(self.across.is_some()).min(start.row - 1);
        CellRange { start: CellPos::new(start.row - up, start.col), end }
    }
}

/// A column of the source to group by, counted from zero, and its caption.
#[derive(Debug, Clone)]
pub struct PivotLabel {
    pub column: usize,
    pub label: String,
}

/// What a PivotTable works out from a column of the source, counted from zero.
#[derive(Debug, Clone)]
pub struct PivotShown {
    pub column: usize,
    pub how: Aggregate,
    pub label: String,
}

/// A native chart. Its data stays in the sheet: every series points at cells.
#[derive(Debug, Clone)]
pub struct Chart {
    pub name: String,
    pub kind: ChartKind,
    pub title: Option<String>,
    /// Smaller lines under the title. Excel has no place of its own for either.
    pub subtitle: Option<String>,
    pub source: Option<String>,
    /// What the chart shows, for screen readers.
    pub alt: Option<String>,
    /// The cell its top left corner sits in.
    pub at: CellPos,
    /// Width and height in pixels.
    pub size: (u32, u32),
    pub series: Vec<Series>,
    /// More series drawn another way in the same chart, such as a line over columns.
    pub combo: Option<(ChartKind, Vec<Series>)>,
    pub category_axis: Axis,
    pub value_axis: Axis,
    /// The value axis on the right, for the series that use it.
    pub second_axis: Axis,
    pub legend: Legend,
    /// Whether cells in hidden rows are left out, as those are that a table's filter hides.
    pub only_visible: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Axis {
    pub title: Option<String>,
    /// An Excel number format; the cells' own when `None`.
    pub format: Option<String>,
    /// The ends of a value axis. Excel chooses them when `None`.
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub hidden: bool,
    /// Whether days along a category axis keep their true distance or stand evenly. Excel decides by
    /// the cells when `None`.
    pub by_date: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChartKind {
    Column,
    ColumnStacked,
    ColumnPercent,
    Bar,
    BarStacked,
    BarPercent,
    Line,
    Area,
    AreaStacked,
    Scatter,
    Pie,
    Doughnut,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Legend {
    #[default]
    None,
    Top,
    Right,
    Bottom,
}

#[derive(Debug, Clone)]
pub struct Series {
    pub name: SeriesName,
    /// The labels along the axis, or the x values of a scatter chart.
    pub categories: Option<ChartRange>,
    pub values: ChartRange,
    /// Left out for a pie or a doughnut, whose slices each need their own. Without one, columns and lines
    /// are not seen.
    pub color: Option<u32>,
    /// The colour of columns below zero, when that is another one.
    pub below: Option<u32>,
    /// The colour of each point that differs from the series'. A line gets a dot there.
    pub points: Vec<Option<u32>>,
    /// Prints each value beside its mark.
    pub labels: bool,
    /// An Excel number format for those; the cells' own when `None`.
    pub label_format: Option<String>,
    /// Cells with what the labels say instead of the values.
    pub texts: Option<ChartRange>,
    /// Whether the legend names the series.
    pub is_listed: bool,
    /// Measures the series on the second axis.
    pub second_axis: bool,
}

#[derive(Debug, Clone)]
pub enum SeriesName {
    Text(String),
    Cell(ChartRange),
}

/// A range that a chart reads, on the sheet with this name.
#[derive(Debug, Clone)]
pub struct ChartRange {
    pub sheet: String,
    pub range: CellRange,
}
