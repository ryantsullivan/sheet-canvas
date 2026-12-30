//! Turns a calculated workbook and its kit into what the writer takes. What Excel has no way to hold
//! is left out, and each such thing comes back as a sentence for the person.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use rust_xlsxwriter as xl;
use sheet_chart::{Look, entry_color, point_color, sign_colors};
use sheet_kit::Theme as KitTheme;
use sheet_kit::color::contrast;
use sheet_model::address::col_number;
use sheet_model::calc::{self, CellRef, RangeRef, filtered_lines, hidden_lines};
use sheet_model::cells::{CellLine, Content, is_sheet_name};
use sheet_model::files::{self, FilterValue, Item, Op, Operand, StopAt, StopEnd};
use sheet_model::filter::{literal, passes};
use sheet_model::ids::left;
use sheet_model::link;
use sheet_model::numfmt::NumberFormat;
use sheet_model::reference::{SheetRange, is_name, name_formula, quoted};
use sheet_model::spark::{Spark, SparkKind};
use sheet_model::style::{CellStyle, Color, Edge, Rgb};
use sheet_model::{CellPos, CellRange, CellValue, Date, ErrorCode, MAX_COLS, MAX_ROWS, Role};
use sheet_trace::parse::Area;
use sheet_trace::{Case, Filled, Kind as Part, Model, parse};

use crate::book::{
    ArrayFormula, Axis, Band, Book, Border, Cell, Chart, ChartKind, ChartLook, ChartRange, Comment,
    Conditional, ConditionalRule, Filter, Legend, Line, Name, Print, ScaleAt, Scenario, Series,
    SeriesName, Sheet, Style, Table, Theme, Validation, ValidationRule,
};
use crate::chart::check_one;
use crate::layout::groups;
use crate::native;
use crate::sparks::Around;
use crate::waterfall::{self, Waterfall};
use crate::xlsx::{check_formula, check_name};
use crate::{check_conditional, check_merge, check_validation, threads};
use sheet_model::functions::is_function;

/// The links that Excel takes on one sheet.
const MOST_LINKS: usize = 65_530;

/// The most cells that a note names.
const MOST_NAMED: usize = 5;

/// The size of a column and a row that say nothing else, in pixels, as the page draws them.
const COLUMN: f64 = 96.0;
const ROW: f64 = 24.0;

/// Excel's largest row, 409 points, and its largest column, 255 characters, in pixels.
const TALLEST: f64 = 409.0 / 0.75;
const WIDEST: f64 = 1790.0;

/// A dashboard's grid: columns, and pixels for a column, a row and the space between them.
const ACROSS: u32 = 12;
const TILE: (f64, f64, f64) = (80.0, 64.0, 16.0);

/// The longest text of a cell.
const LONGEST_TEXT: usize = 32_767;
/// The least width and height at which a chart still says something, in pixels.
const SMALLEST: u32 = 48;
/// The longest number format, and the longest name of a table's column.
const LONGEST_CODE: usize = 255;

/// The most points of a series that get a colour of their own, as on the page.
const MOST_POINTS: usize = 10_000;

/// The most cells of one of Excel's scenarios.
const MOST_INPUTS: usize = 32;
/// What the workbook without a scenario is called, here and in the canvas.
const AS_IS: &str = "Base";

/// A workbook ready to write, and what was left out of it.
pub struct Export {
    pub book: Book,
    pub notes: Vec<String>,
}

/// The ids of the pivots that are PivotTables in the file of this workbook. Its results are those of all its
/// pivots and linked sources.
pub fn native_pivots(model: &Model) -> BTreeSet<String> {
    let pivots = &model.book.pivots;
    if pivots.is_empty() {
        return BTreeSet::new();
    }
    let book = workbook(model, false, &[]).book;
    let is_native = |pivot: &files::Pivot| {
        let Some(at) = model.locate(&pivot.at, None) else { return false };
        let mut there = book.sheets[at.sheet as usize].pivots.iter();
        there.any(|one| one.name == pivot.name && one.range.start == at.range.start)
    };
    pivots.iter().filter(|(_, pivot)| is_native(pivot)).map(|(id, _)| id.clone()).collect()
}

/// `comments` puts every open comment on its cell as a note. `cases` are the workbook's scenarios.
pub fn workbook(model: &Model, comments: bool, cases: &[Case]) -> Export {
    workbook_with(model, comments, cases, &BTreeSet::new())
}

/// [`workbook`], for one whose PivotTables were chosen with [`native_pivots`] before other pivots became
/// formulas.
pub fn workbook_with(
    model: &Model,
    comments: bool,
    cases: &[Case],
    chosen: &BTreeSet<String>,
) -> Export {
    let kit = model.kit;
    let theme = kit.excel_theme();
    let accents = theme.accents;
    let colors = [theme.dark1, theme.light1, theme.dark2, theme.light2].into_iter();
    let colors: Vec<u32> =
        colors.chain(accents).chain([theme.link, theme.followed_link]).map(hex).collect();
    let look = Look::new(kit, KitTheme::Light);
    let charts = &kit.charts;
    let mut to = Mapper {
        model,
        look: &look,
        titles: Vec::new(),
        sheets: HashMap::new(),
        moved: HashMap::new(),
        tables: HashSet::new(),
        gone: HashSet::new(),
        still: HashSet::new(),
        lists: Vec::new(),
        notes: Vec::new(),
    };
    // What the file calls things comes first, because formulas are written only if it has them.
    to.name_sheets();
    let tables = to.tables();
    to.lists = tables.iter().filter_map(|(sheet, table)| rows_of(*sheet, table)).collect();
    let names = to.names();
    to.formats();
    let mut book = Book {
        title: Some(model.book.workbook.name.clone()).filter(|name| !name.is_empty()),
        mark: None,
        font: Some((kit.font.excel.clone(), kit.font.size)),
        column_width: Some(COLUMN),
        row_height: Some(ROW),
        theme: colors.try_into().ok().map(|colors| Theme { name: kit.label.clone(), colors }),
        chart_look: ChartLook {
            font: Some(kit.font.excel.clone()),
            size: charts.size,
            text: Some(hex(look.text)),
            title_size: charts.title.size,
            title_bold: charts.title.bold,
            title_color: Some(hex(look.title.0)),
            axis: Some(hex(look.axis)),
            gridlines: look.gridlines.map(hex),
            line_width: charts.line_width,
            gap: charts.gap,
        },
        sheets: Vec::new(),
        names,
    };
    let order = model.book.sheet_order();
    for (index, id) in (0..).zip(&order) {
        let tables = tables.iter().filter(|(on, _)| *on == index).map(|(_, table)| table.clone());
        book.sheets.push(to.sheet(index, id, tables.collect()));
    }
    to.follow_still(&mut book);
    to.charts(&mut book.sheets);
    let pivots = native::pivots(model, &mut book, chosen);
    to.worked_out(&pivots);
    to.fixed_totals(&book);
    to.scenarios(cases, &mut book.sheets);
    if comments {
        to.comments(&mut book.sheets);
    }
    // Rules come last, because what Excel allows in them depends on the tables of every sheet.
    for (index, id) in order.iter().enumerate() {
        to.rules(index, id, &mut book);
    }
    Export { book, notes: to.notes }
}

/// Whether Excel gets `value` back when it types the text of it into a cell, as it does for a scenario.
fn can_type(value: &CellValue) -> bool {
    match value {
        CellValue::Number(n) => n.is_finite(),
        CellValue::Bool(_) => true,
        CellValue::Text(text) => {
            // Numbers, times, formulas and most dates start with a digit or a sign.
            let first = text.trim_start().chars().next();
            let plain = first.is_some_and(|c| c.is_alphabetic());
            let is_word = |word: &str| text.trim().eq_ignore_ascii_case(word);
            plain && !is_word("true") && !is_word("false") && !is_month(text)
        }
        CellValue::Blank | CellValue::Error { .. } => false,
    }
}

/// Whether `text` is a month and numbers, such as `Mar 5, 2027 10:00 AM`, which Excel reads as a date.
fn is_month(text: &str) -> bool {
    const MONTHS: [&str; 12] = [
        "january",
        "february",
        "march",
        "april",
        "may",
        "june",
        "july",
        "august",
        "september",
        "october",
        "november",
        "december",
    ];
    let text = text.trim().to_lowercase();
    let word = text.find(|c: char| !c.is_alphabetic()).unwrap_or(text.len());
    let (word, rest) = text.split_at(word);
    let is_name = |month: &&str| word.len() >= 3 && month.starts_with(word);
    MONTHS.iter().any(is_name)
        && rest.contains(|c: char| c.is_ascii_digit())
        && rest.chars().all(|c| c.is_alphanumeric() || " -/.,':".contains(c))
        // A time can end the date.
        && rest
            .split(|c: char| !c.is_alphabetic())
            .all(|part| matches!(part, "" | "a" | "p" | "am" | "pm"))
}

/// Text reads on a fill from this contrast on, the AA level of the WCAG.
const READS: f64 = 4.5;

/// How well one colour reads on another.
fn reads(ink: u32, fill: u32) -> f64 {
    let rgb = |color: u32| {
        let [_, r, g, b] = color.to_be_bytes();
        Rgb(r, g, b)
    };
    contrast(rgb(ink), rgb(fill))
}

fn ink_of(look: &CellStyle) -> Color {
    look.color.clone().unwrap_or_else(|| Color::token("text"))
}

fn hex(Rgb(r, g, b): Rgb) -> u32 {
    u32::from_be_bytes([0, r, g, b])
}

/// How many cells of one range get a checkbox when the sheet ends before it does.
const MOST_BOXES: u64 = 20_000;

/// The rows of a table, without its header and its totals.
fn rows_of(sheet: u32, table: &Table) -> Option<RangeRef> {
    let (mut start, mut end) = (table.range.start, table.range.end);
    start.row += 1;
    end.row -= u32::from(table.totals);
    (start.row <= end.row).then(|| RangeRef { sheet, range: CellRange::new(start, end) })
}

struct Mapper<'a> {
    model: &'a Model<'a>,
    /// The name of each sheet in the file, by its place.
    titles: Vec<String>,
    /// The sheets and tables a formula can read by the name the workbook gives them, in lower case,
    /// and the place of each sheet.
    sheets: HashMap<String, u32>,
    /// Sheets that formulas read by another name in the file, by their lower case name.
    moved: HashMap<String, String>,
    tables: HashSet<String>,
    /// Names that are left out, in lower case, and the sheet each one belongs to.
    gone: HashSet<(Option<u32>, String)>,
    /// Cells whose formula is not in the file, only its value.
    still: HashSet<CellRef>,
    /// The rows of the tables, without their headers and totals.
    lists: Vec<RangeRef>,
    look: &'a Look,
    notes: Vec<String>,
}

impl Mapper<'_> {
    /// Excel wants a name for every sheet, up to 31 characters long and like no other.
    fn name_sheets(&mut self) {
        let book = self.model.book;
        let names: Vec<&str> =
            book.sheet_order().into_iter().map(|id| book.sheet_name(id)).collect();
        let taken: Vec<String> = names.iter().map(|name| name.to_lowercase()).collect();
        for (i, name) in names.iter().enumerate() {
            let is_known = is_sheet_name(name) && !taken[..i].contains(&taken[i]);
            if is_known {
                self.sheets.insert(taken[i].clone(), i as u32);
            }
            // Excel keeps this name for itself.
            let is_reserved = taken[i] == "history";
            if is_known && !is_reserved {
                self.titles.push(name.to_string());
                continue;
            }
            let stem = if is_known { name } else { "Sheet" };
            let spare = (i + 1..).map(|n| format!("{stem} {n}"));
            let mut free = spare.filter(|name| {
                let is = |other: &String| other.eq_ignore_ascii_case(name);
                !taken.iter().any(is) && !self.titles.iter().any(is)
            });
            let title = free.next().unwrap_or_default();
            self.notes.push(format!(
                "The sheet {name} is called {title} in the file, because Excel cannot have its name."
            ));
            if is_known {
                self.moved.insert(taken[i].clone(), title.clone());
            }
            self.titles.push(title);
        }
    }

    /// A formula as the file has it, with the names that sheets have there.
    fn written(&self, formula: &str) -> String {
        let mut out = formula.to_string();
        let Some(read) = parse(formula).ok().filter(|_| !self.moved.is_empty()) else { return out };
        let mut found = Vec::new();
        read.each(&mut |part| {
            if let Part::Area(Area { sheets: Some(sheets), .. })
            | Part::Name { sheets: Some(sheets), .. } = &part.kind
            {
                found.push((part.span.clone(), sheets));
            }
        });
        // From the end on, so that the places before stay where they are.
        found.sort_by_key(|(span, _)| std::cmp::Reverse(span.start));
        for (span, sheets) in found {
            let moved =
                |name: &String| self.moved.get(&name.to_lowercase()).unwrap_or(name).clone();
            let (first, last) = (moved(&sheets.first), sheets.last.as_ref().map(moved));
            if sheets.external || (first == sheets.first && last == sheets.last) {
                continue;
            }
            let text = &formula[span.clone()];
            let name = match last {
                Some(last) => format!("'{}'", format!("{first}:{last}").replace('\'', "''")),
                None => quoted(&first),
            };
            // A range can name its sheet at both corners.
            let (from, to) = match unquoted(text, ':').filter(|_| sheets.last.is_none()) {
                Some(at) => (&text[..at], &text[at..]),
                None => (text, ""),
            };
            let from =
                unquoted(from, '!').map_or(from.to_string(), |at| name.clone() + &from[at..]);
            let to = unquoted(to, '!').map_or(to.to_string(), |at| format!(":{name}{}", &to[at..]));
            out.replace_range(span, &(from + &to));
        }
        out
    }

    fn written_when(&self, when: &files::Comparison) -> files::Comparison {
        let one = |value: &Operand| match value {
            Operand::Text(text) if text.starts_with('=') => Operand::Text(self.written(text)),
            other => other.clone(),
        };
        files::Comparison { value: one(&when.value), to: when.to.as_ref().map(one), ..when.clone() }
    }

    /// Whether a formula on a sheet reads a sheet, a table or a name that the file does not have.
    /// Excel would repair the file or show an error where the workbook has a value. The formula of a
    /// name is on no sheet, unless the name belongs to one.
    fn is_lost(&self, formula: &str, on: Option<u32>) -> bool {
        // Whether every sheet has the name it has in the workbook.
        let is_same = self.sheets.len() == self.titles.len() && self.moved.is_empty();
        let text = formula;
        let Ok(formula) = parse(formula) else {
            // One that cannot be read may name anything that is gone or has another name.
            return !self.gone.is_empty() || !is_same;
        };
        // The name of a sheet comes before one of the workbook.
        let is_gone = |name: &str, on: Option<u32>| {
            let name = name.to_lowercase();
            let own = on.filter(|on| {
                self.model.book.workbook.names.iter().any(|other| {
                    other.name.to_lowercase() == name && self.home(other) == Some(Some(*on))
                })
            });
            self.gone.contains(&(own, name))
        };
        let mut lost = false;
        formula.each_free(&mut |part| {
            let sheets = match &part.kind {
                Part::Area(area) => &area.sheets,
                Part::Name { sheets, name } => {
                    let of = sheets.as_ref().map(|of| self.sheets.get(&of.first.to_lowercase()));
                    lost |= is_gone(name, of.map_or(on, Option::<&u32>::copied));
                    sheets
                }
                // A function of Excel's own comes before a name that is spelled like it.
                Part::Call { name, args } => {
                    // A link names its sheet in a text as well, after a `#`.
                    let is_web = matches!(
                        args.first().map(|to| &to.kind),
                        Some(Part::Text(to)) if !to.contains('#')
                    );
                    lost |= name == "HYPERLINK" && !is_web && !is_same;
                    lost |= !is_function(name) && is_gone(name, on);
                    // It reads something by a text, which keeps the name from the workbook.
                    lost |= name == "INDIRECT" && !(is_same && self.gone.is_empty());
                    &None
                }
                Part::Table(table) => {
                    let is_there = |name: &String| self.tables.contains(&name.to_lowercase());
                    lost |= !table.table.as_ref().is_none_or(is_there);
                    &None
                }
                // All that an array fills, which Excel only knows of a formula.
                Part::Spill(of) if !self.still.is_empty() => {
                    let from = self.locate(&text[of.span.clone()], on);
                    lost |= from.is_some_and(|from| {
                        self.still.contains(&CellRef { sheet: from.sheet, cell: from.range.start })
                    });
                    &None
                }
                _ => &None,
            };
            if let Some(sheets) = sheets {
                let mut names = [Some(&sheets.first), sheets.last.as_ref()].into_iter().flatten();
                let is_there = |name: &String| self.sheets.contains_key(&name.to_lowercase());
                lost |= sheets.external || !names.all(is_there);
            }
        });
        lost
    }

    /// Leaves out what reads all of an array, as `A5#`, when the file has only the values of that
    /// array, and then what reads that.
    fn follow_still(&mut self, book: &mut Book) {
        let model = self.model;
        let is_formula = |at: CellRef| {
            model.line(at).is_some_and(|line| matches!(line.content, Content::Formula(_)))
        };
        for (sheet, out) in (0..).zip(&book.sheets) {
            let still = out.cells.iter().filter(|(_, cell)| cell.formula.is_none());
            let still = still.map(|(at, _)| CellRef { sheet, cell: *at });
            self.still.extend(still.filter(|at| is_formula(*at)));
        }
        if self.still.is_empty() {
            return;
        }
        loop {
            let (mut names, mut cells) = (Vec::new(), Vec::new());
            for name in &model.book.workbook.names {
                let (home, word) = (self.home(name).flatten(), name.name.to_lowercase());
                let sheet = home.map(|on| &self.titles[on as usize]);
                let is_it =
                    |one: &Name| one.name.to_lowercase() == word && one.sheet.as_ref() == sheet;
                if let Some(at) = book.names.iter().position(is_it)
                    && !self.gone.contains(&(home, word.clone()))
                    && self.is_lost(&name_formula(&name.refers_to), home)
                {
                    names.push(name.name.clone());
                    book.names.remove(at);
                    self.gone.insert((home, word));
                }
            }
            for (sheet, out) in (0..).zip(&book.sheets) {
                for (cell, _) in out.cells.iter().filter(|(_, cell)| cell.formula.is_some()) {
                    let at = CellRef { sheet, cell: *cell };
                    if let Some(Content::Formula(text)) = model.line(at).map(|line| &line.content)
                        && self.is_lost(text, Some(sheet))
                    {
                        cells.push(at);
                    }
                }
            }
            for name in &names {
                self.notes.push(format!(
                    "The name {name} is left out, because it reads something that is not in the file."
                ));
            }
            for at in &cells {
                let sheet = &mut book.sheets[at.sheet as usize];
                self.notes.push(format!(
                    "{}!{}: the formula reads an array that is not in the file as a formula. The file \
                     holds its value alone.",
                    sheet.name, at.cell
                ));
                if let Some(cell) = sheet.cells.get_mut(&at.cell) {
                    (cell.formula, cell.array) = (None, None);
                    cell.value = in_excel(std::mem::replace(&mut cell.value, CellValue::Blank));
                }
            }
            if names.is_empty() && cells.is_empty() {
                return;
            }
            self.still.extend(cells);
        }
    }

    /// The sheet a name belongs to, by its place, if it belongs to one. Nothing when that sheet is
    /// not there.
    fn home(&self, name: &files::DefinedName) -> Option<Option<u32>> {
        let Some(id) = &name.sheet else { return Some(None) };
        let index = self.model.book.sheet_order().iter().position(|sheet| sheet == id)?;
        Some(Some(index as u32))
    }

    /// The cells a text of the workbook stands for. A sheet is known by its name in the workbook,
    /// also when the file and the calculation have another one for it.
    fn locate(&self, text: &str, on: Option<u32>) -> Option<RangeRef> {
        let Ok(SheetRange { sheet, range }) = text.parse() else {
            return self.model.locate(text, on);
        };
        let (book, sheet) = (self.model.book, sheet.to_lowercase());
        let mut order = book.sheet_order().into_iter();
        let index = order.position(|id| book.sheet_name(id).to_lowercase() == sheet)?;
        Some(RangeRef { sheet: index as u32, range })
    }

    /// The Excel code of a number format, when it can be read. The page shows a plain number for
    /// one that cannot, and Excel would repair the file.
    fn code(&self, name: &str) -> Option<String> {
        let code = self.model.format_code(name)?;
        (code != "General" && is_code(code)).then(|| code.to_string())
    }

    fn formats(&mut self) {
        for (name, style) in &self.model.book.styles.styles {
            let border = style.border.iter().flat_map(|border| {
                [&border.top, &border.right, &border.bottom, &border.left].into_iter().flatten()
            });
            let used = style.fill.iter().chain(&style.color);
            let mut used = used.chain(border.filter_map(|edge| edge.color.as_ref()));
            if used.any(|color| self.known(color).is_none()) {
                self.notes.push(format!(
                    "Cells with the style {name} are without one of its colors, because the brand \
                     kit does not have it."
                ));
            }
        }
        for (name, code) in &self.model.book.styles.formats {
            if !is_code(code) {
                self.notes.push(format!(
                    "Cells with the number format {name} show plain numbers, because {code} is not \
                     a format Excel can read."
                ));
            }
        }
    }

    fn sheet(&mut self, index: u32, id: &str, tables: Vec<Table>) -> Sheet {
        let model = self.model;
        let settings = &model.book.sheets[id].settings;
        let name = self.titles[index as usize].clone();
        let mut bands = |of: &[files::Band], most: u32| -> Vec<Band> {
            let all: Vec<Band> = of.iter().filter_map(band).collect();
            if all.iter().any(|band| band.last > most) {
                self.notes.push(format!("{name}: sizes past the end of the sheet are left out."));
            }
            let cut = |band: Band| Band { last: band.last.min(most), ..band };
            all.into_iter().filter(|band| band.first <= most).map(cut).collect()
        };
        let columns = bands(&settings.columns, MAX_COLS);
        let rows = bands(&settings.rows, MAX_ROWS);
        let mut freeze = settings.freeze.as_ref().filter(|by| by.rows > 0 || by.cols > 0);
        if freeze.is_some_and(|by| by.rows >= MAX_ROWS || by.cols >= MAX_COLS) {
            self.notes
                .push(format!("{name}: nothing is frozen, because the sheet ends before that."));
            freeze = None;
        }
        if settings.print.as_ref().is_some_and(|print| print.areas.len() > 1) {
            self.notes
                .push(format!("{name}: Excel prints the cells around its print areas, as one."));
        }
        let mut out = Sheet {
            hidden: model.book.workbook.sheets.iter().any(|sheet| sheet.id == id && sheet.hidden),
            columns,
            rows,
            freeze: freeze.map(|by| CellPos::new(by.rows + 1, by.cols + 1)),
            print: settings.print.as_ref().map(printed).unwrap_or_default(),
            hide_gridlines: settings.gridlines == Some(false),
            tables,
            name: name.clone(),
            ..Sheet::default()
        };
        let mut links = 0;
        // Cells with words that lead somewhere, which Excel has no place for.
        let mut unlinked: Vec<String> = Vec::new();
        let mut sparks = Vec::new();
        for (at, line) in model.all_lines().filter(|(at, _)| at.sheet == index) {
            let value = model.value(at);
            let formula = match &line.content {
                Content::Formula(text) => Some(text.clone()),
                _ => None,
            };
            let mut cell = Cell {
                array: model.array(at).map(|range| ArrayFormula { range, dynamic: true }),
                style: self.style(at, &value),
                value,
                formula,
                link: self.link(line),
                words: self.pieces(at, line),
                comments: Vec::new(),
            };
            match cell.formula.as_deref().and_then(Spark::read) {
                None => {}
                Some(Ok(spark)) => {
                    // A bar shows the number of its cell. The others are beside the cells, which are empty.
                    // Where a formula reads one, it finds the empty text that it finds here.
                    let is_error = matches!(cell.value, CellValue::Error { .. });
                    cell.array = None;
                    cell.formula = match spark.kind {
                        SparkKind::Bar => Some(format!("={}", spark.data)),
                        _ if is_error => None,
                        _ if model.used_by(at).is_empty() => None,
                        _ => Some("=\"\"".into()),
                    };
                    if cell.formula.is_none() && !is_error {
                        cell.value = CellValue::Blank;
                    }
                    if spark.kind == SparkKind::Bar || !is_error {
                        sparks.push((at.cell, spark));
                    }
                }
                Some(Err(why)) => {
                    self.notes.push(format!("{name}!{} has no sparkline. {why}", at.cell));
                    (cell.formula, cell.array) = (None, None);
                }
            }
            let why = cell.formula.as_ref().and_then(|text| {
                if self.is_lost(text, Some(index)) {
                    let why = "the formula reads something that is not in the file by that name.";
                    return Some(format!("{name}!{}: {why}", at.cell));
                }
                let fills =
                    cell.array.map(|array| array.range).filter(|range| range.start != range.end);
                if fills.is_some_and(|range| out.tables.iter().any(|t| t.range.overlaps(&range))) {
                    let why = "the formula fills cells of a table, which Excel does not allow.";
                    return Some(format!("{name}!{}: {why}", at.cell));
                }
                // As the file has it, because another name for a sheet can make it too long.
                let text = self.written(text);
                check_formula(&text, &cell.value, &name, at.cell, &out.tables)
                    .map(|e| e.to_string())
            });
            if let Some(why) = why {
                self.notes.push(format!("{why} The file holds its value alone."));
                (cell.formula, cell.array) = (None, None);
            }
            if cell.formula.is_none() {
                cell.value = in_excel(cell.value);
            }
            if self.shorten(&mut cell.value, &name, at.cell) {
                cell.words.clear();
            }
            if let Content::Text(words) = &line.content {
                let to = words.links();
                if cell.link.is_none() && to.len() == 1 {
                    cell.link = self.written_link(to[0]);
                } else if !to.is_empty() {
                    unlinked.push(at.cell.to_string());
                }
            }
            cell.formula = cell.formula.map(|text| self.written(&text));
            let has_look = line.role.is_some() || line.style.is_some() || line.format.is_some();
            if cell.link.is_some() {
                links += 1;
                if links > MOST_LINKS {
                    cell.link = None;
                }
            }
            if cell.formula.is_some()
                || cell.value != CellValue::Blank
                || has_look
                || cell.link.is_some()
            {
                out.cells.insert(at.cell, cell);
            }
        }
        if links > MOST_LINKS {
            self.notes.push(format!(
                "{name}: only the first {MOST_LINKS} links can be clicked, which is the most that Excel takes \
                 on a sheet."
            ));
        }
        if !unlinked.is_empty() {
            let more = unlinked.len().saturating_sub(MOST_NAMED);
            unlinked.truncate(MOST_NAMED);
            let more = if more > 0 { format!(" and {more} more") } else { String::new() };
            self.notes.push(format!(
                "{name}: Excel has one link for a cell, so the links on single words of {}{more} cannot be \
                 clicked there. The words look as they do here.",
                unlinked.join(", ")
            ));
        }
        let is_hidden = |at: RangeRef| {
            let settings = &model.book.sheets[model.sheet_id(at.sheet)].settings;
            let hides = |of: &[files::Band], from: u32, to: u32| {
                let own = of.iter().filter(|own| own.hidden && !own.filtered).filter_map(band);
                own.into_iter().any(|own| own.first <= to && from <= own.last)
            };
            let CellRange { start, end } = at.range;
            hides(&settings.rows, start.row, end.row)
                || hides(&settings.columns, start.col, end.col)
        };
        let color = |color: &Color| self.color(color);
        let around = Around { model, titles: &self.titles, color: &color, is_hidden: &is_hidden };
        let drawn = crate::sparks::map(&around, index, sparks);
        self.notes.extend(drawn.notes);
        (out.sparks, out.bars) = (drawn.sparks, drawn.bars);
        let is_check = |at: &CellPos| {
            self.model.role(CellRef { sheet: index, cell: *at }) == Some(Role::Check)
        };
        if out.cells.iter().any(|(at, cell)| cell.formula.is_some() && is_check(at)) {
            self.notes.push(format!(
                "{name}: cells that check the workbook keep the color they have now. In Excel their \
                 result changes with the numbers, and their color does not."
            ));
        }
        let whole = CellRange::new(CellPos::new(1, 1), CellPos::new(MAX_ROWS, MAX_COLS));
        let spilled = model.spilled(RangeRef { sheet: index, range: whole });
        let mut filled: HashSet<CellPos> = spilled.map(|(at, _)| at.cell).collect();
        // A cell that another formula can fill as well, with nothing written between the two, may be
        // either's.
        let is_free = |cell: CellPos| {
            let at = CellRef { sheet: index, cell };
            model.line(at).is_none_or(|line| line.content == Content::Blank)
                && model.value(at) != CellValue::Blank
        };
        for (start, cell) in &out.cells {
            let Some(range) = cell.array.map(|array| array.range) else { continue };
            let reaches = |from: CellPos, to: CellPos| {
                let is_past = from.row <= start.row && from.col <= start.col;
                !is_past
                    && from.row <= to.row
                    && from.col <= to.col
                    && CellRange::new(from, to).cells().all(|at| at == from || is_free(at))
            };
            let is_shared = |at: CellPos| {
                before(&at).any(|beside| {
                    let beside = CellRef { sheet: index, cell: beside };
                    let from = match model.filled_by(beside) {
                        Some(from) => from,
                        None if model.can_fill(beside) => beside,
                        None => return false,
                    };
                    from.cell != *start && reaches(from.cell, at)
                })
            };
            let top = range.cells().take_while(|at| at.row == range.start.row);
            let left =
                (range.start.row..=range.end.row).map(|row| CellPos::new(row, range.start.col));
            if top.chain(left).filter(|at| at != start).any(is_shared) {
                range.cells().for_each(|at| _ = filled.remove(&at));
            }
        }
        for (cells, formulas) in self.unclear(index, &filled, &out) {
            for at in &formulas {
                if let Some(cell) = out.cells.get_mut(at) {
                    (cell.formula, cell.array) = (None, None);
                    cell.value = in_excel(std::mem::replace(&mut cell.value, CellValue::Blank));
                }
            }
            let list = |all: &[CellPos]| {
                all.iter().take(5).map(CellPos::to_string).collect::<Vec<_>>().join(", ")
            };
            self.notes.push(match formulas.is_empty() {
                true => format!(
                    "{name}: it is not clear what fills {}, so the file holds the values there.",
                    list(&cells)
                ),
                false => format!(
                    "{name}: it is not clear which formula fills {}, so the file holds the values \
                     of {} alone.",
                    list(&cells),
                    list(&formulas)
                ),
            });
            filled.extend(cells);
        }
        for cell in filled {
            let at = CellRef { sheet: index, cell };
            let mut value = model.value(at);
            let style = self.style(at, &value);
            self.shorten(&mut value, &name, cell);
            out.cells.insert(cell, Cell { value, style, ..Cell::default() });
        }
        for merge in &settings.merges {
            match check_merge(merge, &out.merges, &out) {
                Some(why) => {
                    self.notes.push(format!("{name}!{merge} is not merged, because {why}."))
                }
                None => out.merges.push(*merge),
            }
        }
        out
    }

    /// Cells with a value that no content and no known array gives, each group with the formulas
    /// beside it that may fill it. Arrays are found from the values, and two of them side by side
    /// can be taken for one another.
    fn unclear(
        &self,
        sheet: u32,
        filled: &HashSet<CellPos>,
        out: &Sheet,
    ) -> Vec<(Vec<CellPos>, Vec<CellPos>)> {
        let is_free = |cell: &CellPos| {
            let at = CellRef { sheet, cell: *cell };
            let line = self.model.line(at);
            line.is_none_or(|line| line.content == Content::Blank)
                && self.model.value(at) != CellValue::Blank
        };
        let after = |at: &CellPos| {
            [(at.row, at.col + 1), (at.row + 1, at.col)]
                .into_iter()
                .filter(|(row, col)| *row <= MAX_ROWS && *col <= MAX_COLS)
                .map(|(row, col)| CellPos::new(row, col))
        };
        let formulas = out.cells.iter().filter(|(_, cell)| cell.formula.is_some());
        let mut starts: Vec<CellPos> =
            formulas.map(|(at, _)| at).chain(filled).flat_map(after).collect();
        starts.sort_unstable();
        starts.dedup();
        let mut seen: HashSet<CellPos> = HashSet::new();
        let mut groups = Vec::new();
        for start in starts {
            if filled.contains(&start) || seen.contains(&start) || !is_free(&start) {
                continue;
            }
            let (mut cells, mut beside, mut next) = (Vec::new(), Vec::new(), vec![start]);
            let mut near = Vec::new();
            while let Some(at) = next.pop() {
                if !seen.insert(at) {
                    continue;
                }
                cells.extend(Some(at).filter(|at| !filled.contains(at)));
                next.extend(after(&at).chain(before(&at)).filter(is_free));
                // An array fills cells to the right of its formula and below it, never the others.
                let can_fill = |at: &CellPos| self.model.can_fill(CellRef { sheet, cell: *at });
                beside.extend(before(&at).filter(|at| !is_free(at) && can_fill(at)));
                let is_formula =
                    |at: &CellPos| out.cells.get(at).is_some_and(|cell| cell.formula.is_some());
                near.extend(before(&at).filter(is_formula));
            }
            // Something fills them, also when no formula here is known to do so.
            if beside.is_empty() {
                beside = near;
            }
            cells.sort_unstable();
            beside.sort_unstable();
            beside.dedup();
            groups.push((cells, beside));
        }
        groups
    }

    /// Cuts a text to what Excel can hold, and says whether it did.
    fn shorten(&mut self, value: &mut CellValue, sheet: &str, at: CellPos) -> bool {
        if let CellValue::Text(text) = value
            && let Some(short) = shortened(text, LONGEST_TEXT)
        {
            *text = short;
            self.notes.push(format!("{sheet}!{at}: the text is cut to what Excel can hold."));
            return true;
        }
        false
    }

    /// A colour as the kit has it. One that it does not have is the text's.
    fn color(&self, color: &Color) -> u32 {
        self.known(color).unwrap_or(hex(self.look.text))
    }

    fn known(&self, color: &Color) -> Option<u32> {
        self.model.kit.color(KitTheme::Light, color).map(hex)
    }

    /// A text's colour. One of the kit gives way to another where it cannot be read on a fill that is not
    /// the kit's, as on the page.
    fn readable_on(&self, fill: Option<&Color>, ink: &Color) -> u32 {
        let own = self.color(ink);
        let (Some(Color::Fixed(fill)), Color::Token(_)) = (fill, ink) else { return own };
        if reads(own, hex(*fill)) >= READS {
            return own;
        }
        self.best_on(hex(*fill), own)
    }

    /// The colour that reads best on a fill: `own`, or one of the kit's for text.
    fn best_on(&self, fill: u32, own: u32) -> u32 {
        let others = ["text", "surface"].map(|name| self.color(&Color::token(name)));
        let better = |a: &u32, b: &u32| reads(*a, fill).total_cmp(&reads(*b, fill));
        others.into_iter().chain([own]).max_by(better).unwrap_or(own)
    }

    /// Puts the text right where a rule changes the fill under it, as the page does: Excel keeps the
    /// colour that suits the cell's own fill.
    fn rule_reads(&self, one: &mut Conditional, sheet: &mut Sheet, index: u32) {
        let cells = sheet.cells.iter_mut().filter(|(at, _)| one.range.contains(**at));
        match &mut one.rule {
            ConditionalRule::Cell(_, style) | ConditionalRule::Formula(_, style) => {
                let (Some(fill), None) = (style.fill, style.color) else { return };
                let mut inks = cells.filter_map(|(_, cell)| cell.style.color);
                if inks.any(|ink| reads(ink, fill) < READS) {
                    style.color = Some(self.best_on(fill, self.color(&Color::token("text"))));
                }
            }
            ConditionalRule::ColorScale(_) => {
                for (at, cell) in cells.filter(|(_, c)| matches!(c.value, CellValue::Number(_))) {
                    let look = self.look(CellRef { sheet: index, cell: *at }, &cell.value);
                    cell.style.color = Some(self.color(&ink_of(&look)));
                }
            }
            _ => {}
        }
    }

    /// How a cell looks by its role and its style.
    fn look(&self, at: CellRef, value: &CellValue) -> CellStyle {
        let (model, kit) = (self.model, self.model.kit);
        let line = model.line(at);
        let role = line.and_then(|line| line.role);
        let mut look = role.map(|role| kit.role(role).clone()).unwrap_or_default();
        // In a list the shading of the rows shows, as on the page.
        if role == Some(Role::Input) && self.is_in_list(at) {
            look.fill = None;
        }
        // The typed words beside a check are no check.
        let is_typed = line.is_some_and(|line| matches!(line.content, Content::Text(_)));
        let holds = is_typed || matches!(value, CellValue::Bool(true) | CellValue::Blank);
        if role == Some(Role::Check) && !holds {
            look = look.with(&kit.failed_check);
        }
        if line.is_some_and(|line| link::of(line).is_some()) {
            look = look.with(&link::look());
        }
        let own = line.and_then(|line| model.book.styles.styles.get(line.style.as_ref()?));
        if let Some(own) = own {
            look = look.with(own);
        }
        look
    }

    /// Whether a cell is in a table, between its headers and its totals.
    fn is_in_list(&self, at: CellRef) -> bool {
        self.lists.iter().any(|own| own.sheet == at.sheet && own.range.contains(at.cell))
    }

    /// Where a cell leads, for the file to say. A formula that shows a link says it itself.
    fn link(&mut self, line: &CellLine) -> Option<String> {
        if line.link.is_none() && matches!(line.content, Content::Formula(_)) {
            return None;
        }
        self.written_link(&link::of(line)?)
    }

    fn written_link(&mut self, to: &str) -> Option<String> {
        // A sheet can have another name in the file.
        match to.strip_prefix('#') {
            Some(place) if place.contains('!') => {
                let place = self.written(&format!("={}", place.replace("%20", " ")));
                Some(link::kept(&format!("#{}", place.trim_start_matches('='))))
            }
            _ => Some(to.to_string()),
        }
    }

    /// The pieces of a text whose words look different, each with its whole font.
    fn pieces(&self, at: CellRef, line: &CellLine) -> Vec<(String, Style)> {
        let Content::Text(words) = &line.content else { return Vec::new() };
        if !words.is_marked() {
            return Vec::new();
        }
        let look = self.look(at, &self.model.value(at));
        let runs = words.runs().map(|(text, mark)| {
            let own = look.with(&mark.style());
            let color = Some(self.readable_on(look.fill.as_ref(), &ink_of(&own)));
            (text.to_string(), Style { color, ..self.dressed(&own) })
        });
        runs.collect()
    }

    fn style(&self, at: CellRef, value: &CellValue) -> Style {
        let look = self.look(at, value);
        Style {
            number_format: self.code(self.model.format_name(at)),
            color: Some(self.readable_on(look.fill.as_ref(), &ink_of(&look))),
            ..self.dressed(&look)
        }
    }

    /// A style as the writer takes it, with only what it says.
    fn dressed(&self, look: &CellStyle) -> Style {
        let ink = ink_of(look);
        let edge = |edge: &Option<Edge>| -> Option<(Line, u32)> {
            let edge = edge.as_ref()?;
            Some((edge.line, self.color(edge.color.as_ref().unwrap_or(&ink))))
        };
        let border = look.border.as_ref().map(|border| Border {
            top: edge(&border.top),
            right: edge(&border.right),
            bottom: edge(&border.bottom),
            left: edge(&border.left),
        });
        Style {
            number_format: None,
            font: None,
            size: look.size,
            color: look.color.as_ref().map(|color| self.color(color)),
            fill: look.fill.as_ref().and_then(|fill| self.known(fill)),
            bold: look.bold == Some(true),
            italic: look.italic == Some(true),
            underline: look.underline == Some(true),
            strike: look.strike == Some(true),
            wrap: look.wrap == Some(true),
            indent: look.indent.unwrap_or(0),
            align: look.align,
            vertical: look.vertical,
            border: border.unwrap_or_default(),
            checkbox: false,
        }
    }

    fn filters(&self, table: &files::Table, at: RangeRef) -> Vec<(u32, Filter)> {
        let (first, last) = (at.range.start, at.range.end);
        let rows = first.row + 1..=last.row - u32::from(table.totals);
        let known = table.filters.iter().filter_map(|filter| {
            let lower = filter.column.to_lowercase();
            let col = table.columns.iter().position(|name| name.to_lowercase() == lower)? as u32;
            if let Some(filter) = comparison(filter) {
                return Some((col, filter));
            }
            // The rest go by the values that the column has.
            let (mut texts, mut days, mut blank) = (BTreeSet::new(), BTreeSet::new(), false);
            for row in rows.clone() {
                let cell = CellRef { sheet: at.sheet, cell: CellPos::new(row, first.col + col) };
                let value = self.model.value(cell);
                if !passes(filter, &value)? {
                    continue;
                }
                let day = match value {
                    CellValue::Number(n) if self.model.is_date(cell) => Date::from_serial(n),
                    _ => None,
                };
                match day {
                    _ if value == CellValue::Blank => blank = true,
                    Some(day) => _ = days.insert(day.ymd()),
                    None => _ = texts.insert(self.model.shown(cell)),
                }
            }
            if texts.is_empty() && days.is_empty() && !blank {
                // Excel needs something to look for, also when no row has it.
                let mut all = match &filter.value {
                    FilterValue::One(one) => std::slice::from_ref(one),
                    FilterValue::List(all) => &all[..],
                    FilterValue::Cell { .. } => &[],
                }
                .iter();
                texts.extend(all.next().map(|value| in_filter(&literal(value).0)));
            }
            let (texts, days) = (texts.into_iter().collect(), days.into_iter().collect());
            Some((col, Filter::Values { texts, days, blank }))
        });
        let mut all: Vec<_> = known.collect();
        all.sort_by_key(|(col, _)| *col);
        all.dedup_by_key(|(col, _)| *col);
        all
    }

    fn tables(&mut self) -> Vec<(u32, Table)> {
        let mut out: Vec<(u32, Table)> = Vec::new();
        let typed = self.model.book.tables.values().map(|table| {
            let at = self.locate(&table.range, None);
            let why = format!("{} is not a range in the workbook", table.range);
            let one = at.map(|at| {
                let table = Table {
                    name: table.name.clone(),
                    range: at.range,
                    columns: table.columns.clone(),
                    totals: table.totals,
                    banded: table.banded == Some(true),
                    filters: self.filters(table, at),
                };
                (at.sheet, table)
            });
            (table.name.clone(), one.ok_or(why))
        });
        // The rows of a pivot or a linked source are a table in formulas as well.
        let filled = self.model.results().iter().filter_map(|filled| filled.table.as_ref());
        let filled = filled.map(|table| {
            let one = Table {
                name: table.name.clone(),
                range: table.range.range,
                columns: table.columns.clone(),
                totals: table.totals,
                banded: false,
                filters: Vec::new(),
            };
            (table.name.clone(), Ok((table.range.sheet, one)))
        });
        for (name, one) in typed.chain(filled).collect::<Vec<_>>() {
            let word = name.to_lowercase();
            let fit = one.and_then(|(sheet, one)| match self.unfit(&one, sheet, &out) {
                Some(why) => Err(why),
                None => Ok((sheet, one)),
            });
            match fit {
                Ok(one) => {
                    self.tables.insert(word);
                    out.push(one);
                }
                Err(why) => {
                    // Of two tables with one name, formulas read the first.
                    if !self.tables.contains(&word) {
                        self.gone.insert((None, word));
                    }
                    self.notes.push(format!("The table {name} is left out, because {why}."));
                }
            }
        }
        out
    }

    /// Why Excel cannot hold a table beside the ones it has, if it cannot.
    fn unfit(&self, table: &Table, sheet: u32, others: &[(u32, Table)]) -> Option<String> {
        let (CellRange { start, end }, word) = (table.range, table.name.to_lowercase());
        let names: HashSet<String> = table.columns.iter().map(|name| name.to_lowercase()).collect();
        let typed = |(col, name): (u32, &String)| {
            let line = self.model.line(CellRef { sheet, cell: CellPos::new(start.row, col) });
            let is_same =
                line.is_some_and(|line| matches!(&line.content, Content::Text(t) if t == name));
            (name.is_empty() || !is_same).then(|| CellPos::new(start.row, col))
        };
        if !can_name(&table.name) {
            Some("Excel cannot have a name like that".into())
        } else if self.tables.contains(&word) || self.gone.contains(&(None, word)) {
            Some("another table has its name".into())
        } else if table.columns.len() != table.range.cols() as usize {
            Some("its range does not have one column for each of its columns".into())
        } else if names.len() < table.columns.len() {
            Some("two of its columns have one name".into())
        } else if names.iter().any(|name| shortened(name, LONGEST_CODE).is_some()) {
            Some("one of its columns has a name that is too long for Excel".into())
        } else if end.row - u32::from(table.totals) <= start.row {
            Some("it has no row under its header".into())
        } else if others.iter().any(|(on, one)| *on == sheet && one.range.overlaps(&table.range)) {
            Some("another table covers some of its cells".into())
        } else {
            let at = (start.col..).zip(&table.columns).find_map(typed)?;
            Some(format!("its header cell {at} does not hold the name of the column as a text"))
        }
    }

    /// A range as a name or a rule writes it, held in place.
    fn held(&self, at: RangeRef) -> String {
        let sheet = self.titles[at.sheet as usize].clone();
        SheetRange { sheet, range: at.range }.held()
    }

    fn names(&mut self) -> Vec<Name> {
        let mut out: Vec<Name> = Vec::new();
        // The sheet of each one, and what it says in the workbook when that is not a range.
        let mut said: Vec<(Option<u32>, Option<&str>)> = Vec::new();
        for name in &self.model.book.workbook.names {
            // Only a range is held as it is found. A table or another name stays what it is, so that
            // the name grows with it.
            let place = name.refers_to.parse::<SheetRange>().ok().and(self.model.named(name));
            let refers_to = match place {
                Some(at) => self.held(at),
                None => self.written(&name_formula(&name.refers_to)),
            };
            let home = self.home(name);
            let index = home.flatten();
            // Excel knows a name in any case, and a table's name is one too.
            let word = name.name.to_lowercase();
            let sheet = index.map(|index| self.titles[index as usize].clone());
            // Of two names that are the same, formulas read the first.
            let is_second =
                out.iter().any(|one| one.name.to_lowercase() == word && one.sheet == sheet);
            let is_free = !is_second
                && !self.tables.contains(&word)
                && !self.gone.contains(&(index, word.clone()));
            let is_known = can_name(&name.name);
            let one = Name { name: name.name.clone(), refers_to, sheet };
            let why = if !is_known || !is_free {
                "Excel cannot have a name like that or has it already".to_string()
            } else if place.is_none() && has_bare_cells(&name.refers_to) {
                "it reads cells without the name of their sheet".to_string()
            } else if home.is_none() || !check_name(&one) {
                format!("{} is not something Excel can hold", name.refers_to)
            } else {
                out.push(one);
                said.push((index, place.is_none().then_some(&name.refers_to)));
                continue;
            };
            if home.is_some() && !is_second {
                self.gone.insert((index, word));
            }
            self.notes.push(format!("The name {} is left out, because {why}.", name.name));
        }
        // A name can stand on another one that is left out.
        let is_lost = |to: &Self, (on, text): &(Option<u32>, Option<&str>)| {
            text.is_some_and(|text| to.is_lost(text, *on))
        };
        while let Some(at) = said.iter().position(|one| is_lost(self, one)) {
            let one = out.remove(at);
            let (on, _) = said.remove(at);
            self.gone.insert((on, one.name.to_lowercase()));
            self.notes.push(format!(
                "The name {} is left out, because it reads something that is not in the file.",
                one.name
            ));
        }
        out
    }

    /// The first cell of an anchor that is still there, found as the page finds it.
    fn anchored(&self, anchor: &files::Anchor, sheet: u32) -> Option<CellPos> {
        let ids = &self.model.book.sheets[&anchor.sheet].cells;
        let (from, to) = (&anchor.from, &anchor.to);
        let row = left(|id| ids.rows.place(id), &from.0, &to.0, anchor.a1.rows());
        let col = left(|id| ids.cols.place(id), &from.1, &to.1, anchor.a1.cols());
        if let (Some((row, _)), Some((col, _))) = (row, col) {
            return (row <= MAX_ROWS && col <= MAX_COLS).then(|| CellPos::new(row, col));
        }
        let formula = anchor.formula.as_ref()?;
        let same = |line: &CellLine| matches!(&line.content, Content::Formula(f) if f == formula);
        let start = anchor.a1.start;
        if self.model.line(CellRef { sheet, cell: start }).is_some_and(same) {
            return Some(start);
        }
        let mut found = self.model.lines().filter(|(at, line)| at.sheet == sheet && same(line));
        match (found.next(), found.next()) {
            (Some((at, _)), None) => Some(at.cell),
            _ => None,
        }
    }

    /// Excel keeps the scenarios of each sheet apart, and picking one types its values into the cells.
    /// So one that changes two sheets is on both, and each sheet gets one with the values as they are.
    fn scenarios(&mut self, cases: &[Case], sheets: &mut [Sheet]) {
        for case in cases {
            let mut on: BTreeMap<usize, Vec<(CellPos, CellValue)>> = BTreeMap::new();
            for (at, value) in &case.inputs {
                on.entry(at.sheet as usize).or_default().push((at.cell, value.clone()));
            }
            let is_taken = |index: &usize| {
                let mut there = sheets[*index].scenarios.iter();
                there.any(|other| other.name.to_lowercase() == case.name.to_lowercase())
            };
            let why = if let Some(why) = &case.problem {
                Some(why.trim_end_matches('.'))
            } else if on.is_empty() {
                Some("it changes nothing")
            } else if on.values().any(|inputs| inputs.len() > MOST_INPUTS) {
                Some("Excel allows 32 cells of a sheet in one")
            } else if !on.values().flatten().all(|(_, value)| can_type(value)) {
                Some("Excel would read one of its texts as something else")
            } else if on.keys().any(is_taken) || case.name.eq_ignore_ascii_case(AS_IS) {
                Some("its name is used twice")
            } else {
                None
            };
            if let Some(why) = why {
                let name = &case.name;
                self.notes.push(format!("The scenario {name} is not in the file: {why}."));
                continue;
            }
            if on.len() > 1 {
                let titles: Vec<_> = on.keys().map(|index| &self.titles[*index][..]).collect();
                self.notes.push(format!(
                    "The scenario {} changes cells of more than one sheet, and Excel keeps them apart. \
                     Show it on each of these, and go back to {AS_IS} on them before you show another \
                     one: {}.",
                    case.name,
                    titles.join(", ")
                ));
            }
            let note = case.note.as_ref().map(|n| shortened(n, LONGEST_CODE).unwrap_or(n.clone()));
            for (index, inputs) in on {
                let one = Scenario { name: case.name.clone(), note: note.clone(), inputs };
                sheets[index].scenarios.push(one);
            }
        }
        for (sheet, title) in sheets.iter_mut().zip(&self.titles) {
            let changed = sheet.scenarios.iter().flat_map(|one| &one.inputs);
            let changed: BTreeSet<CellPos> = changed.map(|(at, _)| *at).collect();
            if changed.is_empty() {
                continue;
            }
            let now =
                |at: CellPos| sheet.cells.get(&at).map_or(CellValue::Blank, |c| c.value.clone());
            let inputs: Vec<_> = changed.into_iter().map(|at| (at, now(at))).collect();
            if inputs.len() <= MOST_INPUTS && inputs.iter().all(|(_, value)| can_type(value)) {
                // Excel leaves the cells of the last scenario as they are, so each one also sets back
                // what only the others change.
                for one in &mut sheet.scenarios {
                    let own: HashSet<CellPos> = one.inputs.iter().map(|(at, _)| *at).collect();
                    let rest = inputs.iter().filter(|(at, _)| !own.contains(at));
                    one.inputs.extend(rest.cloned());
                }
                let note = Some("The workbook as it was exported.".to_string());
                sheet.scenarios.insert(0, Scenario { name: AS_IS.into(), note, inputs });
            } else {
                self.notes.push(format!(
                    "{title}: showing a scenario in Excel types over the inputs, and the file has no \
                     scenario to bring them back. Undo it before you show another one."
                ));
            }
        }
    }

    fn comments(&mut self, sheets: &mut [Sheet]) {
        for thread in self.model.book.comments.values() {
            if thread.status != files::Status::Open {
                continue;
            }
            let own = thread.comments.iter().filter(|own| !own.body.trim().is_empty());
            let own = own.map(|own| Comment {
                author: match own.author.name.trim() {
                    // Files from before Claude was called AI have its old name.
                    _ if own.author.is_claude() => "AI".into(),
                    "" => "Somebody".into(),
                    name => name.into(),
                },
                text: own.body.trim().replace("\r\n", "\n"),
                at: Some(own.created_at.clone()),
            });
            let own: Vec<Comment> = own.collect();
            if own.is_empty() {
                continue;
            }
            let order = self.model.book.sheet_order();
            let place = |anchor: &files::Anchor| {
                let index = order.iter().position(|id| *id == anchor.sheet)?;
                Some((index, self.anchored(anchor, index as u32)?))
            };
            let mut places: Vec<(usize, CellPos)> =
                thread.anchors.iter().filter_map(place).collect();
            places.sort_unstable();
            places.dedup();
            if places.is_empty() {
                let words = own.iter().map(|own| format!("{}: {}", own.author, own.text));
                let text = words.collect::<Vec<_>>().join("\n\n");
                let text = shortened(&text, 300).unwrap_or(text);
                self.notes.push(format!("A comment on no cell is not in the file. {text}"));
                continue;
            }
            for (index, at) in places {
                // Excel has one thread for a cell, so what else is said there follows as answers.
                let comments = &mut sheets[index].cells.entry(at).or_default().comments;
                for one in &own {
                    let short = shortened(&one.text, threads::LONGEST);
                    if short.is_some() {
                        let sheet = &self.titles[index];
                        self.notes.push(format!(
                            "{sheet}!{at}: a comment is cut to what Excel can hold."
                        ));
                    }
                    comments.push(Comment {
                        text: short.unwrap_or_else(|| one.text.clone()),
                        ..one.clone()
                    });
                }
            }
        }
    }

    fn rules(&mut self, index: usize, id: &str, book: &mut Book) {
        let settings = &self.model.book.sheets[id].settings;
        let sheet = book.sheets[index].name.clone();
        let unknown = settings.validation.iter().filter(|item| item.known().is_none()).count()
            + settings.conditional.iter().filter(|item| item.known().is_none()).count();
        if unknown > 0 {
            self.notes.push(format!(
                "{sheet}: some rules for its cells ({unknown}) are not in the file, because they are \
                 not of a kind known here."
            ));
        }
        let mut kept: Vec<Validation> = Vec::new();
        let mut boxes: Vec<CellRange> = Vec::new();
        let mut colored = Vec::new();
        for item in settings.validation.iter().filter_map(Item::known) {
            let is_free = |at: CellPos, boxes: &[CellRange]| {
                !boxes.iter().chain(kept.iter().map(|one| &one.range)).any(|own| own.contains(at))
            };
            if matches!(item.rule, files::ValidationRule::Checkbox {}) {
                // Excel has a box as a look of the cell, so each cell with one has to be in the file.
                let sheet = &mut book.sheets[index];
                let mut range = item.range;
                if u64::from(range.rows()) * u64::from(range.cols()) > MOST_BOXES {
                    let last = |of: fn(&CellPos) -> u32| sheet.cells.keys().map(of).max();
                    let (row, col) = (last(|at| at.row), last(|at| at.col));
                    range.end.row = range.end.row.min(row.unwrap_or(0).max(range.start.row));
                    range.end.col = range.end.col.min(col.unwrap_or(0).max(range.start.col));
                    self.notes.push(format!(
                        "{}!{}: only {range} has checkboxes in the file, as far as the sheet is used.",
                        sheet.name, item.range
                    ));
                }
                for at in range.cells().filter(|at| is_free(*at, &boxes)) {
                    let cell = sheet.cells.entry(at).or_default();
                    if matches!(cell.value, CellValue::Bool(_) | CellValue::Blank) {
                        cell.style.checkbox = true;
                    }
                }
                boxes.push(item.range);
                continue;
            }
            let one = Validation {
                range: item.range,
                rule: self.accepts(&item.rule, index as u32),
                message: item.message.clone(),
                allow_blank: item.allow_blank != Some(false),
            };
            let why = if self.reads_lost(&self.said_by(&item.rule, index as u32), index) {
                Some(LOST)
            } else if self.is_block(&item.rule, index as u32) {
                Some("Excel takes a list from one row or one column")
            } else if kept.iter().any(|other| other.range.overlaps(&one.range)) {
                Some("another one covers some of its cells")
            } else {
                check_validation(&one, book)
            };
            if let files::ValidationRule::List { colors, .. } = &item.rule {
                // Excel colors a choice by a rule for its cells, and draws the whole cell on the color.
                let surface = self.model.kit.color(KitTheme::Light, &Color::token("surface"));
                let surface = surface.unwrap_or(Rgb(255, 255, 255));
                let ink = self.color(&Color::token("text"));
                colored.extend(colors.iter().map(|(text, hue)| Conditional {
                    range: item.range,
                    rule: {
                        let style = Style {
                            fill: Some(hex(hue.on(surface))),
                            color: Some(ink),
                            ..Style::default()
                        };
                        match text.parse::<f64>() {
                            // An empty cell equals 0 in Excel.
                            Ok(0.0) => {
                                let at = item.range.start;
                                let filled = format!("=AND({at}=0,{at}<>\"\")");
                                ConditionalRule::Formula(filled, style)
                            }
                            number => {
                                let value = match number {
                                    Ok(n) if n.is_finite() => Operand::Number(n),
                                    _ => Operand::Text(text.clone()),
                                };
                                let when = files::Comparison { op: Op::Equal, value, to: None };
                                ConditionalRule::Cell(when, style)
                            }
                        }
                    },
                }));
            }
            match why {
                None => kept.push(one),
                Some(why) => self.notes.push(format!(
                    "What {sheet}!{} accepts is not checked in the file, because {why}.",
                    one.range
                )),
            }
        }
        book.sheets[index].validation = kept;
        let mut kept = Vec::new();
        for item in settings.conditional.iter().filter_map(Item::known) {
            let mut one = Conditional { range: item.range, rule: self.follows(&item.rule) };
            let said = match &item.rule {
                files::ConditionalRule::Cell { when, .. } => compared(when),
                files::ConditionalRule::Formula { formula, .. } => vec![formula.as_str()],
                _ => Vec::new(),
            };
            let mut why = self.reads_lost(&said, index).then_some(LOST);
            let is_painted = match &item.rule {
                files::ConditionalRule::ColorScale { stops } => {
                    stops.iter().all(|stop| self.known(&stop.color).is_some())
                }
                files::ConditionalRule::DataBar { color } => self.known(color).is_some(),
                _ => true,
            };
            if !is_painted {
                why = Some("the brand kit does not have its color");
            }
            let style = match &item.rule {
                files::ConditionalRule::Cell { style, .. }
                | files::ConditionalRule::Formula { style, .. } => {
                    self.model.book.styles.styles.get(style)
                }
                _ => None,
            };
            let is_off = |style: &CellStyle| {
                [style.bold, style.italic, style.underline, style.strike].contains(&Some(false))
            };
            if style.is_some_and(is_off) {
                self.notes.push(format!(
                    "The conditional format on {sheet}!{} does not turn off bold, italic, underline \
                     or strikethrough in the file.",
                    one.range
                ));
            }
            let is_thick = |edge: &Option<Edge>| {
                edge.as_ref().is_some_and(|edge| {
                    matches!(edge.line, Line::Medium | Line::Thick | Line::Double)
                })
            };
            // Excel's rules change the font's look, the fill, the format and thin borders alone.
            let is_more = |style: &CellStyle| {
                let border = style.border.as_ref();
                style.size.is_some()
                    || style.align.is_some()
                    || style.vertical.is_some()
                    || style.wrap.is_some()
                    || style.indent.is_some()
                    || border.is_some_and(|border| {
                        [&border.top, &border.right, &border.bottom, &border.left]
                            .into_iter()
                            .any(is_thick)
                    })
            };
            if style.is_some_and(is_more) {
                self.notes.push(format!(
                    "The conditional format on {sheet}!{} does not change the size of the text, its \
                     place in the cell or the width of the borders in the file.",
                    one.range
                ));
            }
            match why.or_else(|| check_conditional(&one, book)) {
                None => {
                    self.rule_reads(&mut one, &mut book.sheets[index], index as u32);
                    kept.push(one);
                }
                Some(why) => self.notes.push(format!(
                    "A conditional format on {sheet}!{} is left out, because {why}.",
                    one.range
                )),
            }
        }
        // The sheet's own rules win.
        kept.extend(colored.into_iter().filter(|one| check_conditional(one, book).is_none()));
        book.sheets[index].conditional = kept;
    }

    /// Whether a formula of a rule reads something that the file does not have.
    fn reads_lost(&self, formulas: &[&str], sheet: usize) -> bool {
        formulas.iter().any(|text| self.is_lost(text, Some(sheet as u32)))
    }

    /// Whether a list comes from cells in several rows and columns.
    fn is_block(&self, rule: &files::ValidationRule, sheet: u32) -> bool {
        let files::ValidationRule::List { source: Some(source), .. } = rule else { return false };
        let found = self.locate(source.strip_prefix('=').unwrap_or(source), Some(sheet));
        found.is_some_and(|at| at.range.rows() > 1 && at.range.cols() > 1)
    }

    /// The formulas a validation is written with. The range of a list is found, whatever its sheet is
    /// called in the file.
    fn said_by<'a>(&self, rule: &'a files::ValidationRule, sheet: u32) -> Vec<&'a str> {
        use files::ValidationRule as Rule;
        match rule {
            Rule::List { source: Some(source), .. } => {
                let text = source.strip_prefix('=').unwrap_or(source);
                let is_found =
                    text.parse::<SheetRange>().is_ok() && self.locate(text, Some(sheet)).is_some();
                if is_found { Vec::new() } else { vec![source] }
            }
            Rule::List { .. } | Rule::Checkbox {} => Vec::new(),
            Rule::Integer(when)
            | Rule::Decimal(when)
            | Rule::Date(when)
            | Rule::TextLength(when) => compared(when),
            Rule::Formula { formula } => vec![formula],
        }
    }

    fn accepts(&self, rule: &files::ValidationRule, sheet: u32) -> ValidationRule {
        match rule {
            files::ValidationRule::Checkbox {} => {
                ValidationRule::List(vec!["TRUE".into(), "FALSE".into()])
            }
            files::ValidationRule::List { source: Some(source), .. } => {
                let source = source.strip_prefix('=').unwrap_or(source);
                let named = &self.model.book.workbook.names;
                let is_name = named.iter().any(|name| name.name.eq_ignore_ascii_case(source));
                ValidationRule::Source(match self.locate(source, Some(sheet)) {
                    Some(at) if !is_name => self.held(at),
                    _ => self.written(&format!("={source}")),
                })
            }
            files::ValidationRule::List { values, .. } => {
                let text = |value: &Operand| match value {
                    Operand::Number(n) => n.to_string(),
                    Operand::Text(text) => text.clone(),
                };
                ValidationRule::List(values.iter().flatten().map(text).collect())
            }
            files::ValidationRule::Integer(when) => {
                ValidationRule::Integer(self.written_when(when))
            }
            files::ValidationRule::Decimal(when) => {
                ValidationRule::Decimal(self.written_when(when))
            }
            files::ValidationRule::Date(when) => ValidationRule::Date(self.written_when(when)),
            files::ValidationRule::TextLength(when) => {
                ValidationRule::TextLength(self.written_when(when))
            }
            files::ValidationRule::Formula { formula } => {
                ValidationRule::Formula(self.written(formula))
            }
        }
    }

    fn follows(&self, rule: &files::ConditionalRule) -> ConditionalRule {
        let style = |name: &str| {
            let style = self.model.book.styles.styles.get(name);
            style.map(|style| self.dressed(style)).unwrap_or_default()
        };
        match rule {
            files::ConditionalRule::Cell { when, style: name } => {
                ConditionalRule::Cell(self.written_when(when), style(name))
            }
            files::ConditionalRule::Formula { formula, style: name } => {
                ConditionalRule::Formula(self.written(formula), style(name))
            }
            files::ConditionalRule::ColorScale { stops } => {
                let stop = |stop: &files::Stop| {
                    let at = match &stop.at {
                        StopAt::End(StopEnd::Min) => ScaleAt::Lowest,
                        StopAt::End(StopEnd::Max) => ScaleAt::Highest,
                        StopAt::Number(n) => ScaleAt::Number(*n),
                        StopAt::Percentile { percentile, .. } => ScaleAt::Percentile(*percentile),
                    };
                    (at, self.color(&stop.color))
                };
                ConditionalRule::ColorScale(stops.iter().map(stop).collect())
            }
            files::ConditionalRule::DataBar { color } => {
                ConditionalRule::DataBar(self.color(color))
            }
            files::ConditionalRule::Icons { set, reverse } => {
                ConditionalRule::Icons { set: *set, reverse: *reverse }
            }
        }
    }

    /// Puts every chart on its sheet. One that only a dashboard shows goes beside the cells of the
    /// dashboard's sheet, in the order and the size of its tile.
    fn charts(&mut self, sheets: &mut Vec<Sheet>) {
        let book = self.model.book;
        let order = book.sheet_order();
        // A chart can have a place of its own and stand on dashboards as well.
        let mut placed: Vec<(&str, usize, CellPos, (u32, u32))> = Vec::new();
        for (id, chart) in &book.charts {
            if let Some(place) = &chart.place
                && let Some(on) = order.iter().position(|id| *id == place.sheet)
            {
                let wanted = (place.width.round() as u32, place.height.round() as u32);
                // Hidden cells have no room, and past the end of the sheet Excel has no place.
                let columns = Lines::new(&sheets[on].columns, COLUMN, WIDEST, MAX_COLS);
                let rows = Lines::new(&sheets[on].rows, ROW, TALLEST, MAX_ROWS);
                let fit = |lines: &Lines, from: u32, wanted: u32| {
                    (lines.room(from, f64::from(wanted) + 2.0) - 2.0).max(0.0) as u32
                };
                let size =
                    (fit(&columns, place.cell.col, wanted.0), fit(&rows, place.cell.row, wanted.1));
                let title = chart.title.as_deref().unwrap_or(id);
                if size.0 < SMALLEST || size.1 < SMALLEST {
                    self.notes.push(format!(
                        "The chart {id} is not on {}, because its visible cells leave no room.",
                        self.titles[on]
                    ));
                    continue;
                }
                if size != wanted {
                    self.notes.push(format!(
                        "The chart {title} is smaller in the file, because the visible cells of {} \
                         end there.",
                        self.titles[on]
                    ));
                }
                placed.push((id, on, place.cell, size));
            }
        }
        for (id, dashboard) in &book.dashboards {
            let Some(on) = order.iter().position(|sheet| sheet == id) else { continue };
            let there: Vec<(&str, CellPos, (u32, u32))> =
                placed.iter().filter(|one| one.1 == on).map(|one| (one.0, one.2, one.3)).collect();
            self.words(dashboard, on);
            for (chart, at, size) in beside(dashboard, &sheets[on], &there) {
                match at {
                    Some(at) => placed.push((chart, on, at, size)),
                    None => self.notes.push(format!(
                        "The chart {chart} is not on {}, because its visible cells leave no room.",
                        self.titles[on]
                    )),
                }
            }
        }
        // The cells that waterfalls draw go on a sheet of their own, after the others.
        let steps = sheets.len();
        let is_taken = |name: &str| sheets.iter().any(|own| own.name.eq_ignore_ascii_case(name));
        let names = (2..).map(|n| format!("{} {n}", waterfall::SHEET));
        let name = std::iter::once(waterfall::SHEET.to_string()).chain(names);
        let name = name.into_iter().find(|name| !is_taken(name)).unwrap_or_default();
        sheets.push(Sheet { name, hidden: true, ..Sheet::default() });
        for (id, chart) in &book.charts {
            let title = chart.title.as_deref().unwrap_or(id);
            let mut places = placed.iter().filter(|one| one.0 == id).peekable();
            let is_told = self
                .notes
                .iter()
                .any(|note| note.starts_with(&format!("The chart {id} is not on ")));
            if places.peek().is_none() && !is_told {
                self.notes
                    .push(format!("The chart {title} is left out, because no sheet shows it."));
            } else if places.peek().is_some() {
                self.marks(title, chart);
            }
            for &(_, on, at, size) in places {
                let made = self.chart(id, chart, at, size, &mut sheets[steps]);
                let made = made.and_then(|chart| {
                    let refused = check_one(&chart, sheets).err();
                    refused.map_or(Ok(chart), |why| Err(format!("Excel would not draw it. {why}")))
                });
                match made {
                    Ok(chart) => sheets[on].charts.push(chart),
                    Err(why) => {
                        let why = why.trim_end_matches('.');
                        self.notes.push(format!("The chart {title} is left out, because {why}."));
                        break;
                    }
                }
            }
        }
        if sheets[steps].cells.is_empty() {
            sheets.truncate(steps);
        }
    }

    /// A fixed total is a formula in the file, which only a formula or rule that asks for that can tell.
    fn fixed_totals(&mut self, book: &Book) {
        let asks = |text: &str| {
            let text = text.to_uppercase();
            text.contains("ISFORMULA(") || text.contains("FORMULATEXT(")
        };
        let is_asked = self.model.graph.formulas().any(|(_, formula)| asks(&formula.text))
            || self.model.book.workbook.names.iter().any(|name| asks(&name.refers_to))
            || self.model.book.sheets.values().any(|sheet| {
                asks(&format!("{:?}", (&sheet.settings.conditional, &sheet.settings.validation)))
            });
        if !is_asked {
            return;
        }
        let fixed = book.sheets.iter().flat_map(|sheet| {
            let cells = sheet.cells.keys().filter(|at| sheet.is_fixed_total(**at));
            cells.map(|at| format!("{}!{at}", sheet.name))
        });
        let fixed: Vec<String> = fixed.collect();
        if let Some(first) = fixed.first() {
            self.notes.push(format!(
                "Excel takes only formulas in the totals row of a table, so a typed total there, such as \
                 {first}, is a formula in the file. What asks whether it is one gets another answer in Excel."
            ));
        }
    }

    /// Tells of the rows that are worked out from elsewhere and so in no cell.
    fn worked_out(&mut self, tables: &HashSet<String>) {
        let book = self.model.book;
        let pivots = book.pivots.values().map(|one| ("pivot", &one.name, Some(&one.at)));
        let data = book.data.values().map(|one| ("linked source", &one.name, one.at.as_ref()));
        for (what, name, at) in pivots.chain(data) {
            let Some(at) = at else { continue };
            if what == "pivot" && tables.contains(at) {
                self.notes.push(format!(
                    "The pivot {name} at {at} is a PivotTable in the file. It follows its source when \
                     the file is opened, and when it is refreshed in Excel."
                ));
                continue;
            }
            self.notes.push(match self.model.result_named(name) {
                None => format!("The {what} {name} at {at} is not in the file."),
                Some(Filled { problem: Some(why), cut: false, .. }) => {
                    format!("The {what} {name} at {at} has no rows in the file. {why}")
                }
                Some(filled) => {
                    let part = if filled.cut { "the first of its rows" } else { "its rows" };
                    format!(
                        "The {what} {name} at {at} is in the file with {part} as they are now. They \
                         no longer follow {}.",
                        filled.from
                    )
                }
            });
        }
    }

    /// Tells what the page writes on a chart that Excel has no way to.
    fn marks(&mut self, title: &str, spec: &files::Chart) {
        use files::ChartKind as Kind;
        let is_filtered = spec.series.iter().any(|one| {
            let count = self.length(&one.values);
            !self.filtered(&one.values, count).is_empty()
        });
        if spec.kind != Kind::Waterfall && is_filtered && !self.leaves_out(spec) {
            self.notes.push(format!(
                "The chart {title} shows the rows that a filter hides too in Excel, because it reads other \
                 cells that are hidden, and Excel leaves out either all of them or none."
            ));
        }
        let is_area = |one: &files::Series| match spec.kind {
            Kind::Area | Kind::AreaStacked => true,
            Kind::Combo => one.drawn_as == Some(files::SeriesKind::Area),
            _ => false,
        };
        let has_dots = spec.series.iter().filter(|one| is_area(one)).any(|one| {
            let drawn = self.drawn(spec, &one.values, self.length(&one.values));
            !one.highlight.is_empty() || (0..drawn.len()).any(|at| is_alone(&drawn, at))
        });
        if has_dots {
            self.notes.push(format!(
                "The chart {title} has no dots on its areas, because Excel cannot mark a point there."
            ));
        }
        let is_column = |one: &&files::Series| match spec.kind {
            Kind::Column => true,
            Kind::Combo => {
                !matches!(one.drawn_as, Some(files::SeriesKind::Line | files::SeriesKind::Area))
            }
            _ => false,
        };
        let is_second = |one: &files::Series| one.axis == Some(files::AxisSide::Secondary);
        let mut sides = spec.series.iter().filter(is_column).map(is_second);
        if sides.next().is_some_and(|first| sides.any(|side| side != first)) {
            self.notes.push(format!(
                "The chart {title} has the columns of its second axis in front of the others and \
                 narrower, because Excel cannot put the two side by side."
            ));
        }
        let is_line = |one: &&files::Series| {
            spec.kind == Kind::Combo && one.drawn_as == Some(files::SeriesKind::Line)
        };
        let has_second = spec.series.iter().filter(is_column).any(is_second);
        if has_second && spec.series.iter().filter(is_line).any(|one| !is_second(one)) {
            self.notes.push(format!(
                "The chart {title} has columns on its second axis, which Excel draws over the lines \
                 on the first."
            ));
        }
        let is_stack =
            matches!(spec.kind, Kind::ColumnStacked | Kind::BarStacked | Kind::AreaStacked);
        let is_share = matches!(spec.kind, Kind::ColumnStacked100 | Kind::BarStacked100);
        if spec.kind == Kind::Waterfall {
            self.notes.push(format!(
                "The waterfall {title} is a chart of stacked columns in the file, which follows its \
                 numbers. Its bars are worked out on the hidden sheet {}.",
                waterfall::SHEET
            ));
            if is_filtered {
                self.notes.push(format!(
                    "The waterfall {title} leaves out the rows that a filter hides now. It does not \
                     follow that filter in Excel, so change it here and export again."
                ));
            }
            return;
        }
        let is_whole = is_stack || is_share;
        let (mut texts, mut errors) = (0, 0);
        for one in &spec.series {
            for value in self.seen(spec, &one.values, self.length(&one.values)) {
                match value {
                    CellValue::Text(_) | CellValue::Bool(_) => texts += 1,
                    CellValue::Error { .. } => errors += 1,
                    _ => {}
                }
            }
        }
        if is_whole && texts + errors > 0 {
            self.notes.push(format!(
                "The chart {title} has stacks with a part that is not a number. Excel draws them \
                 without that part, where the page leaves them out."
            ));
        } else if errors > 0 {
            self.notes.push(format!(
                "The chart {title} reads cells that hold an error ({errors}). The page leaves a gap \
                 there, and Excel can draw zero or join the points beside it."
            ));
        }
        if !is_whole && texts > 0 {
            self.notes.push(format!(
                "The chart {title} reads cells that hold no number ({texts}). Excel draws them as \
                 zero, where the page leaves a gap."
            ));
        }
        let has_hole = |one: &files::Series| {
            let values = self.seen(spec, &one.values, self.length(&one.values));
            let first = values.iter().position(|value| *value != CellValue::Blank);
            first.is_some_and(|first| values[first..].contains(&CellValue::Blank))
        };
        if !is_whole && spec.series.iter().any(|one| is_area(one) && has_hole(one)) {
            self.notes.push(format!(
                "The chart {title} has an area with blank cells between its values. Excel draws them \
                 as zero, where the page leaves a gap."
            ));
        }
        let longest = spec.series.iter().map(|one| self.length(&one.values)).max().unwrap_or(0);
        if longest > MOST_POINTS {
            self.notes.push(format!(
                "The chart {title} shows all of its {longest} points in Excel, where the page draws \
                 the first {MOST_POINTS}."
            ));
        }
        if self.days(spec) == Some(Days::Lost) {
            self.notes.push(format!(
                "The chart {title} has its dates evenly apart in the file, and not by their distance."
            ));
        }
        if is_share && spec.series.iter().any(|one| one.labels) {
            self.notes.push(format!(
                "The chart {title} has no labels, because Excel would show amounts and not shares."
            ));
        }
    }

    /// Tells which words of a dashboard are in no cell and so not in the file.
    fn words(&mut self, dashboard: &files::Dashboard, on: usize) {
        fn typed(words: &files::Words) -> Option<&str> {
            match words {
                files::SeriesName::Text(text) => Some(text.trim()),
                files::SeriesName::Cell { .. } => None,
            }
        }
        let tiles = || dashboard.tiles.iter().filter_map(Item::known);
        let notes = tiles().filter_map(|tile| match &tile.kind {
            files::TileKind::Note { text } => Some(text),
            _ => None,
        });
        let titles = tiles().filter_map(|tile| tile.title.as_ref());
        let own =
            [&dashboard.title, &dashboard.takeaway, &dashboard.subtitle].into_iter().flatten();
        let filters = dashboard.filters.iter().filter_map(Item::known);
        let filters = filters.filter_map(|filter| filter.label.as_ref());
        let compared = tiles().filter_map(|tile| match &tile.kind {
            files::TileKind::Kpi { compare: Some(with), .. } => with.label.as_ref(),
            _ => None,
        });
        let controls = dashboard.controls.iter().filter_map(Item::known);
        let filters = filters.chain(controls.filter_map(|control| control.label.as_ref()));
        let words = own.chain(filters).chain(titles).chain(compared).chain(notes);
        let mut words: Vec<&str> = words.filter_map(typed).collect();
        let lines = self.model.lines().filter(|(at, _)| at.sheet as usize == on);
        let held: HashSet<&str> = lines
            .filter_map(|(_, line)| match &line.content {
                Content::Text(text) => Some(text.trim()),
                _ => None,
            })
            .collect();
        let mut told = HashSet::new();
        words.retain(|word| !held.contains(word) && told.insert(*word));
        let is_chart = |tile: &files::Tile| matches!(tile.kind, files::TileKind::Chart { .. });
        if words.is_empty() && tiles().all(is_chart) {
            return;
        }
        let sheet = &self.titles[on];
        let mut note = format!(
            "{sheet}: Excel gets the cells and charts behind this dashboard. To share it as it looks here, export it as a web page."
        );
        if !words.is_empty() {
            note += &format!(" These words show only on the dashboard: {}", words.join(" / "));
        }
        self.notes.push(note);
    }

    /// How many cells of a series count: the blank ones at its end are room to grow into.
    fn length(&self, range: &str) -> usize {
        let Some(RangeRef { sheet, range }) = self.locate(range, None) else { return 0 };
        let (from, count) = (range.start, range.rows().max(range.cols()));
        let filled = |i: &u32| {
            let cell = match range.rows() {
                1 => CellPos::new(from.row, from.col + i),
                _ => CellPos::new(from.row + i, from.col),
            };
            self.model.value(CellRef { sheet, cell }) != CellValue::Blank
        };
        (0..count).rev().find(filled).map_or(0, |last| last as usize + 1)
    }

    /// The first cells of a series.
    fn values(&self, range: &str, count: usize) -> Vec<CellValue> {
        let Some(at) = self.locate(range, None) else { return Vec::new() };
        let value = |cell| self.model.value(CellRef { sheet: at.sheet, cell });
        at.range.cells().take(count).map(value).collect()
    }

    /// Which of the first cells of a series hold a number.
    fn drawn(&self, spec: &files::Chart, range: &str, count: usize) -> Vec<bool> {
        self.seen(spec, range, count).iter().map(|v| matches!(v, CellValue::Number(_))).collect()
    }

    /// Which of the first cells of a series are in rows that the filter of a table hides, by their place
    /// from 0. The page draws the others.
    fn filtered(&self, range: &str, count: usize) -> Vec<usize> {
        let Some(at) = self.locate(range, None) else { return Vec::new() };
        let settings = &self.model.book.sheets[self.model.sheet_id(at.sheet)].settings;
        let out: Vec<Band> = settings.rows.iter().filter(|b| b.filtered).filter_map(band).collect();
        if out.is_empty() {
            return Vec::new();
        }
        let cells = at.range.cells().take(count).enumerate();
        let is_out = |cell: &CellPos| out.iter().any(|b| (b.first..=b.last).contains(&cell.row));
        cells.filter(|(_, cell)| is_out(cell)).map(|(n, _)| n).collect()
    }

    /// Whether Excel is to leave out the hidden cells of a chart: those that a filter hides, and only when
    /// it reads no others that are hidden, which the page draws.
    fn leaves_out(&self, spec: &files::Chart) -> bool {
        let is_filtered =
            |one: &files::Series| !self.filtered(&one.values, self.length(&one.values)).is_empty();
        if spec.kind == files::ChartKind::Waterfall || !spec.series.iter().any(is_filtered) {
            return false;
        }
        let longest = spec.series.iter().map(|one| self.length(&one.values)).max().unwrap_or(1);
        let longest = longest.max(1) as u32 - 1;
        let series = spec.series.iter().flat_map(|one| [Some(&one.values), one.x.as_ref()]);
        let ranges = series.chain([spec.categories.as_ref()]).flatten();
        let is_hidden = |text: &String| {
            let Some(at) = self.locate(text, None) else { return false };
            let settings = &self.model.book.sheets[self.model.sheet_id(at.sheet)].settings;
            let hides = |of: &[files::Band], from: u32, to: u32| {
                let lines = of.iter().filter_map(|own| {
                    let at = band(own)?;
                    Some(calc::Lines {
                        first: at.first,
                        last: at.last,
                        hidden: own.hidden,
                        filtered: own.filtered,
                        level: at.level,
                        collapsed: at.collapsed,
                    })
                });
                let lines: Vec<calc::Lines> = lines.collect();
                let filtered = filtered_lines(&lines);
                let is_out = |at: u32| filtered.iter().any(|(a, b)| (*a..=*b).contains(&at));
                let hidden = hidden_lines(&lines).into_iter();
                // What the filter hides as well is out in any case.
                hidden.flat_map(|(a, b)| a.max(from)..=b.min(to)).any(|at| !is_out(at))
            };
            // Of the range only what the chart in the file reads.
            let CellRange { start, mut end } = at.range;
            match at.range.rows() {
                1 => end.col = end.col.min(start.col.saturating_add(longest)),
                _ => end.row = end.row.min(start.row.saturating_add(longest)),
            }
            hides(&settings.rows, start.row, end.row)
                || hides(&settings.columns, start.col, end.col)
        };
        !ranges.into_iter().any(is_hidden)
    }

    /// The first cells of a series that the chart draws in Excel.
    fn seen(&self, spec: &files::Chart, range: &str, count: usize) -> Vec<CellValue> {
        let values = self.values(range, count);
        if !self.leaves_out(spec) {
            return values;
        }
        let out = self.filtered(range, count);
        let values = values.into_iter().enumerate().filter(|(at, _)| !out.contains(at));
        values.map(|(_, value)| value).collect()
    }

    /// The first cells of a waterfall, with a blank for each that a filter hides.
    fn steps(&self, range: &str) -> Vec<CellValue> {
        let count = self.length(range);
        let mut values = self.values(range, count);
        for at in self.filtered(range, count) {
            values[at] = CellValue::Blank;
        }
        values
    }

    /// Which values of a waterfall are totals, by their place from 0.
    fn totals(&self, one: &files::Series) -> Vec<usize> {
        let Some(at) = self.locate(&one.values, None) else { return Vec::new() };
        let marked = one.totals.iter().filter_map(|text| self.locate(text, None));
        let marked: Vec<RangeRef> = marked.filter(|own| own.sheet == at.sheet).collect();
        let is_total = |cell: &CellPos| marked.iter().any(|own| own.range.contains(*cell));
        let cells = at.range.cells().take(self.length(&one.values)).enumerate();
        cells.filter(|(_, cell)| is_total(cell)).map(|(n, _)| n).collect()
    }

    /// How the days along a chart stand, when its categories are dates.
    fn days(&self, spec: &files::Chart) -> Option<Days> {
        use files::{ChartKind as Kind, SeriesKind};
        let count = spec.series.iter().map(|one| self.length(&one.values)).max()?;
        let range = spec.categories.as_deref()?;
        let at = self.locate(range, None)?;
        let is_dates = |cell| self.model.is_date(CellRef { sheet: at.sheet, cell });
        let cells = at.range.cells().take(count).filter(|cell| is_dates(*cell));
        let numbers =
            cells.filter_map(|cell| match self.model.value(CellRef { sheet: at.sheet, cell }) {
                CellValue::Number(n) => Some(n),
                _ => None,
            });
        let days: Vec<f64> = numbers.collect();
        if days.is_empty() || count < 2 {
            return None;
        }
        // With one that is no date, the page has all of them evenly apart.
        if days.len() < count {
            return Some(Days::Even);
        }
        let steps: Vec<f64> = days.windows(2).map(|pair| pair[1] - pair[0]).collect();
        let is_line = match spec.kind {
            Kind::Line | Kind::Area | Kind::AreaStacked => true,
            Kind::Combo => spec
                .series
                .iter()
                .all(|one| matches!(one.drawn_as, Some(SeriesKind::Line | SeriesKind::Area))),
            _ => false,
        };
        let (is_up, is_down) = (steps.iter().all(|s| *s > 0.0), steps.iter().all(|s| *s < 0.0));
        // The page keeps columns apart evenly, and dates that are in no order.
        if !is_line || !(is_up || is_down) {
            return Some(Days::Even);
        }
        // Excel's axis of dates knows whole days, from the first to the last, and a second value axis
        // would bring one of its own.
        let is_whole = days.iter().all(|day| day.fract() == 0.0);
        // A stack has one axis, whatever its series say.
        let has_two = spec.kind != Kind::AreaStacked
            && spec.series.iter().any(|one| one.axis == Some(files::AxisSide::Secondary));
        if is_up && is_whole && !has_two {
            return Some(Days::Apart);
        }
        let is_even = steps.iter().all(|step| (step - steps[0]).abs() < 1e-6);
        Some(if is_even { Days::Even } else { Days::Lost })
    }

    /// Settles the ends of a value axis by the values on it, as the page does. Ends that leave
    /// nothing between them and the values are left out.
    ///
    /// Columns, bars and areas grow from zero, but Excel starts their axis higher when the values lie
    /// close together. An axis like that gets its end at zero. Any other is left to Excel, which has
    /// room for numbers that change.
    fn settle(&self, axis: &mut Axis, spec: &files::Chart, second: bool, has_two: bool) {
        use files::{ChartKind as Kind, SeriesKind};
        let on = |one: &&files::Series| {
            (has_two && one.axis == Some(files::AxisSide::Secondary)) == second
        };
        let grows = |one: &files::Series| match spec.kind {
            Kind::Line | Kind::Scatter => false,
            Kind::Combo => one.drawn_as != Some(SeriesKind::Line),
            _ => true,
        };
        let is_pile = matches!(spec.kind, Kind::ColumnStacked | Kind::BarStacked);
        let is_stack = is_pile || spec.kind == Kind::AreaStacked;
        let mut ends: Vec<f64> = Vec::new();
        // The whole of each stack, by its place, where there is one. Columns and bars pile up what is
        // below zero on its own.
        let mut stacks: Vec<[Option<f64>; 2]> = Vec::new();
        for one in spec.series.iter().filter(on) {
            let values = self.seen(spec, &one.values, self.length(&one.values));
            if spec.kind == Kind::Waterfall {
                ends = Waterfall::ends(&self.steps(&one.values), &self.totals(one));
                break;
            }
            for (at, value) in values.into_iter().enumerate() {
                let CellValue::Number(n) = value else { continue };
                if is_stack {
                    stacks.resize(stacks.len().max(at + 1), [None; 2]);
                    *stacks[at][usize::from(is_pile && n < 0.0)].get_or_insert(0.0) += n;
                } else {
                    ends.push(n);
                }
            }
        }
        ends.extend(stacks.into_iter().flatten().flatten());
        if matches!(spec.kind, Kind::ColumnStacked100 | Kind::BarStacked100) {
            // Each stack is whole, above zero, below it, or shared between the two.
            let has = |is: fn(f64) -> bool| ends.iter().any(|n| is(*n));
            let (up, down) = (has(|n| n > 0.0), has(|n| n < 0.0));
            ends = vec![if down { -1.0 } else { 0.0 }, if up || !down { 1.0 } else { 0.0 }];
        }
        if ends.is_empty() {
            return;
        }
        let low = ends.iter().copied().fold(f64::INFINITY, f64::min);
        let high = ends.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let does_grow = spec.series.iter().filter(on).any(grows);
        fit(axis, low, high, does_grow);
        // Excel starts at zero by itself unless the values differ by less than a sixth.
        const CLOSE: f64 = 0.8;
        if !does_grow {
            return;
        }
        if low > 0.0 && low > high * CLOSE && axis.max.is_none_or(|max| max > 0.0) {
            axis.min = axis.min.or(Some(0.0));
        } else if high < 0.0 && high < low * CLOSE && axis.min.is_none_or(|min| min < 0.0) {
            axis.max = axis.max.or(Some(0.0));
        }
    }

    fn chart(
        &self,
        id: &str,
        spec: &files::Chart,
        at: CellPos,
        size: (u32, u32),
        steps: &mut Sheet,
    ) -> Result<Chart, String> {
        use files::ChartKind as Kind;
        let is_pie = matches!(spec.kind, Kind::Pie | Kind::Doughnut);
        let is_waterfall = spec.kind == Kind::Waterfall;
        // A pie has one ring, as on the page.
        let shown = if is_pie || is_waterfall { 1 } else { spec.series.len() };
        let lengths = spec.series.iter().take(shown).map(|one| self.length(&one.values));
        // A chart that waits for its numbers keeps the whole of its ranges.
        let longest = lengths.max().filter(|most| *most > 0).unwrap_or(MOST_POINTS) as u32 - 1;
        let read = |text: &str| -> Result<ChartRange, String> {
            let found = self.locate(text, None);
            let at = found.ok_or_else(|| format!("{text} is not a range in the workbook"))?;
            if at.range.rows() > 1 && at.range.cols() > 1 {
                return Err(format!("{text} is more than one row or column"));
            }
            let sheet = self.titles[at.sheet as usize].clone();
            // As long as the page draws it. Blank cells at the end would squeeze the chart.
            let (from, to) = (at.range.start, at.range.end);
            let last = match at.range.rows() {
                1 => CellPos::new(to.row, to.col.min(from.col.saturating_add(longest))),
                _ => CellPos::new(to.row.min(from.row.saturating_add(longest)), to.col),
            };
            Ok(ChartRange { sheet, range: CellRange::new(from, last) })
        };
        let kind = match spec.kind {
            Kind::Column | Kind::Combo => ChartKind::Column,
            Kind::ColumnStacked | Kind::Waterfall => ChartKind::ColumnStacked,
            Kind::ColumnStacked100 => ChartKind::ColumnPercent,
            Kind::Bar => ChartKind::Bar,
            Kind::BarStacked => ChartKind::BarStacked,
            Kind::BarStacked100 => ChartKind::BarPercent,
            Kind::Line => ChartKind::Line,
            Kind::Area => ChartKind::Area,
            Kind::AreaStacked => ChartKind::AreaStacked,
            Kind::Scatter => ChartKind::Scatter,
            Kind::Pie => ChartKind::Pie,
            Kind::Doughnut => ChartKind::Doughnut,
        };
        if spec.series.is_empty() {
            return Err("it has no series".into());
        }
        if is_pie {
            let parts = self.seen(spec, &spec.series[0].values, longest as usize + 1);
            let number = |part: &CellValue| match part {
                CellValue::Blank => Some(0.0),
                CellValue::Number(n) => Some(*n),
                _ => None,
            };
            let Some(parts) = parts.iter().map(number).collect::<Option<Vec<f64>>>() else {
                return Err("a part of it is not a number, so its shares are not known".into());
            };
            if parts.iter().any(|part| *part < 0.0) || parts.iter().sum::<f64>() <= 0.0 {
                return Err("its parts are below zero or come to nothing".into());
            }
        }
        if spec.kind == Kind::Scatter {
            let has_gap = spec.series.iter().any(|one| {
                let Some(x) = one.x.as_deref() else { return false };
                let count = self.length(&one.values);
                let (across, up) =
                    (self.drawn(spec, x, count), self.drawn(spec, &one.values, count));
                // One text makes Excel number all the points, wherever it is.
                let is_text = |x: &CellValue| matches!(x, CellValue::Text(_) | CellValue::Bool(_));
                self.seen(spec, x, longest as usize + 1).iter().any(is_text)
                    || (0..up.len()).any(|at| up[at] && across.get(at) != Some(&true))
            });
            if has_gap {
                return Err(
                    "a point has no number along the bottom, and Excel would move the others"
                        .into(),
                );
            }
        }
        // Bars and stacks have only one value axis, as on the page.
        let has_two = matches!(spec.kind, Kind::Column | Kind::Line | Kind::Area | Kind::Combo);
        let is_share = matches!(kind, ChartKind::ColumnPercent | ChartKind::BarPercent);
        let mut plots: Vec<(ChartKind, Vec<Series>)> = Vec::new();
        for (i, one) in spec.series.iter().enumerate().take(shown) {
            let values = read(&one.values)?;
            let kind = match (spec.kind, one.drawn_as) {
                (Kind::Combo, Some(files::SeriesKind::Line)) => ChartKind::Line,
                (Kind::Combo, Some(files::SeriesKind::Area)) => ChartKind::Area,
                _ => kind,
            };
            let across = if spec.kind == Kind::Scatter { &one.x } else { &spec.categories };
            // By the place of what is drawn, without the rows that a filter hides.
            let drawn = self.drawn(spec, &one.values, self.length(&one.values));
            let count = drawn.len();
            // Where Excel draws the rows of a filter too, the places count the others, as on the page.
            let extra = match self.leaves_out(spec) {
                true => Vec::new(),
                false => self.filtered(&one.values, count),
            };
            let place = |at: usize| {
                let before = extra.iter().filter(|out| **out < at).count();
                // The filtered ones come after all that the page draws, so they take no colour from those.
                if extra.contains(&at) { count - extra.len() + before } else { at - before }
            };
            let own = hex(entry_color(spec, self.look, i));
            let signs = sign_colors(spec, self.look, i);
            let seen = match signs {
                Some(_) => self.seen(spec, &one.values, self.length(&one.values)),
                None => Vec::new(),
            };
            let number = |at: usize| match seen.get(at) {
                Some(CellValue::Number(n)) => Some(*n),
                _ => None,
            };
            let color =
                |at: usize| Some(hex(point_color(spec, self.look, i, place(at), number(at))));
            let is_lit = |at: usize| one.highlight.contains(&(place(at) as u32 + 1));
            let points = match (kind, &one.highlight[..]) {
                (ChartKind::Pie | ChartKind::Doughnut, _) => (0..count).map(color).collect(),
                // A line gets a dot on the points that stand out and on those with no neighbour,
                // which it would not show.
                (ChartKind::Line, _) => {
                    let dot = |at| match is_lit(at) {
                        true => color(at),
                        false => is_alone(&drawn, at).then_some(own),
                    };
                    let dots: Vec<_> = (0..count).map(dot).collect();
                    if dots.iter().any(Option::is_some) { dots } else { Vec::new() }
                }
                (_, []) => Vec::new(),
                // Those that stand out keep the colour that Excel gives them by their sign.
                _ if signs.is_some() => {
                    (0..count).map(|at| color(at).filter(|_| !is_lit(at))).collect()
                }
                _ => (0..count).map(color).collect(),
            };
            let label_format = signs.map(|_| {
                let code = self.locate(&one.values, None).and_then(|at| {
                    let at = CellRef { sheet: at.sheet, cell: at.range.start };
                    self.code(self.model.format_name(at))
                });
                waterfall::signed(code.as_deref())
            });
            let name = match &one.name {
                Some(files::SeriesName::Text(name)) => SeriesName::Text(name.clone()),
                Some(files::SeriesName::Cell { range, .. }) => {
                    // Of more cells, such as a merged heading, the first holds the name.
                    let at = self.locate(range, None);
                    let at = at.ok_or_else(|| format!("{range} is not a range in the workbook"))?;
                    let sheet = self.titles[at.sheet as usize].clone();
                    SeriesName::Cell(ChartRange { sheet, range: CellRange::cell(at.range.start) })
                }
                None => SeriesName::Text(format!("Series {}", i + 1)),
            };
            let series = Series {
                name,
                categories: across.as_deref().map(read).transpose()?,
                values,
                color: Some(own),
                below: signs.map(|(_, below)| hex(below)),
                points,
                // Excel would write the amounts, where the page writes the shares.
                labels: one.labels && !is_share,
                label_format,
                texts: None,
                is_listed: true,
                second_axis: has_two && one.axis == Some(files::AxisSide::Secondary),
            };
            match plots.iter_mut().find(|(of, _)| *of == kind) {
                Some((_, all)) => all.push(series),
                None => plots.push((kind, vec![series])),
            }
        }
        if plots.len() > 2 {
            return Err("it has columns, lines and areas, and only two of them fit in one".into());
        }
        // Lines lie on top of what they share the plot with.
        plots.sort_by_key(|(kind, _)| match kind {
            ChartKind::Area => 0,
            ChartKind::Line => 2,
            _ => 1,
        });
        let mut plots = plots.into_iter();
        let (kind, mut series) = plots.next().ok_or("it has no series")?;
        let mut combo = plots.next();
        if is_waterfall {
            let own = series.remove(0);
            let one = &spec.series[0];
            let first = |text: &str| {
                let at = self.locate(text, None)?;
                Some(CellRef { sheet: at.sheet, cell: at.range.start })
            };
            let name = match (own.name, &one.name) {
                (SeriesName::Cell(at), Some(files::SeriesName::Cell { range, .. })) => {
                    let says = first(range).map(|at| self.model.value(at));
                    (Some(at), says.unwrap_or_default())
                }
                (SeriesName::Text(name), Some(_)) => (None, CellValue::Text(name)),
                _ => (None, CellValue::Blank),
            };
            let count = own.values.range.cells().count();
            let made = Waterfall {
                spec,
                look: self.look,
                held: self.values(&one.values, count),
                filtered: self.filtered(&one.values, count),
                totals: self.totals(one),
                values: own.values,
                categories: own.categories,
                named: spec
                    .categories
                    .as_deref()
                    .map(|text| self.values(text, count))
                    .unwrap_or_default(),
                named_format: spec
                    .categories
                    .as_deref()
                    .and_then(first)
                    .and_then(|at| self.code(self.model.format_name(at))),
                name,
                format: first(&one.values).and_then(|at| self.code(self.model.format_name(at))),
            };
            let (columns, labels) = made.write(steps);
            series = columns;
            combo = labels.map(|labels| (ChartKind::Line, labels));
        }
        let axis = |axis: Option<&files::Axis>| {
            let axis = axis?;
            // Ends the wrong way round say nothing, and the page leaves them out as well.
            let is_scale = axis.min.zip(axis.max).is_none_or(|(min, max)| min < max);
            Some(Axis {
                title: axis.title.clone(),
                // A format that is named wins over that of the cells, also when it is the plain one.
                format: axis
                    .format
                    .as_deref()
                    .map(|name| self.code(name).unwrap_or_else(|| "General".to_string())),
                min: axis.min.filter(|_| is_scale),
                max: axis.max.filter(|_| is_scale),
                hidden: axis.hidden,
                by_date: None,
            })
        };
        let axes = spec.axes.as_ref();
        // An axis without a format takes that of its cells, as on the page.
        let of_cells = |second: bool| {
            let on = |one: &&files::Series| {
                (has_two && one.axis == Some(files::AxisSide::Secondary)) == second
            };
            let at = self.locate(&spec.series.iter().find(on)?.values, None)?;
            let at = CellRef { sheet: at.sheet, cell: at.range.start };
            self.code(self.model.format_name(at))
        };
        let value_axis = |on: Option<&files::Axis>, second: bool| {
            let mut axis = axis(on).unwrap_or_default();
            axis.format = axis.format.or_else(|| of_cells(second).filter(|_| !is_share));
            if !is_pie {
                self.settle(&mut axis, spec, second && has_two, has_two);
            }
            axis
        };
        let mut across = axis(axes.and_then(|axes| axes.category.as_ref())).unwrap_or_default();
        across.by_date = self.days(spec).map(|days| days == Days::Apart);
        if across.format.is_none() && (across.by_date.is_some() || spec.kind == Kind::Scatter) {
            // The writer below us has a format of its own for an axis of dates, and not every program
            // looks for that of the cells.
            let draws = |one: &&files::Series| {
                let count = self.length(&one.values);
                let is_number = |value: &CellValue| matches!(value, CellValue::Number(_));
                let mut y = self.seen(spec, &one.values, count).into_iter();
                match one.x.as_deref().map(|x| self.seen(spec, x, count)) {
                    Some(x) => y.zip(x).any(|(y, x)| is_number(&y) && is_number(&x)),
                    None => y.any(|y| is_number(&y)),
                }
            };
            let of = match spec.kind {
                // As on the page, that of the first series with a point. It may only count them.
                Kind::Scatter => spec.series.iter().find(draws).and_then(|one| one.x.as_deref()),
                _ => spec.categories.as_deref(),
            };
            let at = of.and_then(|range| self.locate(range, None));
            across.format = at.and_then(|at| {
                let first = CellRef { sheet: at.sheet, cell: at.range.start };
                self.code(self.model.format_name(first))
            });
        }
        if spec.kind == Kind::Scatter {
            let x = spec.series.iter().flat_map(|one| {
                let count = self.length(&one.values);
                match one.x.as_deref() {
                    Some(x) => self.seen(spec, x, count),
                    None => (1..=count).map(|n| CellValue::Number(n as f64)).collect(),
                }
            });
            let x = x.filter_map(|value| match value {
                CellValue::Number(n) => Some(n),
                _ => None,
            });
            let ends = |(low, high): (f64, f64), n: f64| (low.min(n), high.max(n));
            let (low, high) = x.fold((f64::INFINITY, f64::NEG_INFINITY), ends);
            fit(&mut across, low, high, false);
        } else {
            // Categories have no ends, and the page draws them all.
            (across.min, across.max) = (None, None);
        }
        let entries = match spec.kind {
            _ if is_pie => 2,
            // It draws only the first.
            Kind::Waterfall => 1,
            _ => spec.series.len(),
        };
        let legend = match (spec.legend, self.model.kit.charts.legend) {
            (Some(files::Legend::None), _) => Legend::None,
            (Some(files::Legend::Top), _) => Legend::Top,
            (Some(files::Legend::Right), _) => Legend::Right,
            (Some(files::Legend::Bottom), _) => Legend::Bottom,
            // One series is named by the title.
            (None, _) if entries < 2 => Legend::None,
            (None, sheet_kit::Legend::None) => Legend::None,
            (None, sheet_kit::Legend::Top) => Legend::Top,
            (None, sheet_kit::Legend::Right) => Legend::Right,
            (None, sheet_kit::Legend::Bottom) => Legend::Bottom,
        };
        Ok(Chart {
            name: id.to_string(),
            kind,
            title: spec.title.clone(),
            subtitle: spec.subtitle.clone(),
            source: spec.source.clone(),
            alt: spec.alt.clone().or_else(|| spec.title.clone()),
            at,
            size,
            series,
            combo,
            category_axis: across,
            value_axis: value_axis(axes.and_then(|axes| axes.value.as_ref()), false),
            second_axis: value_axis(axes.and_then(|axes| axes.secondary.as_ref()), true),
            legend,
            only_visible: self.leaves_out(spec),
        })
    }
}

const LOST: &str = "it reads something that is not in the file by that name";

fn compared(when: &files::Comparison) -> Vec<&str> {
    fn formula(value: &Operand) -> Option<&str> {
        match value {
            Operand::Text(text) => Some(text.as_str()).filter(|text| text.starts_with('=')),
            Operand::Number(_) => None,
        }
    }
    [Some(&when.value), when.to.as_ref()].into_iter().flatten().filter_map(formula).collect()
}

/// The cells to the left of one and above it, from which an array can fill it.
fn before(at: &CellPos) -> impl Iterator<Item = CellPos> + use<> {
    [(at.row, at.col - 1), (at.row - 1, at.col)]
        .into_iter()
        .filter(|(row, col)| *row > 0 && *col > 0)
        .map(|(row, col)| CellPos::new(row, col))
}

/// Whether a formula reads cells and does not say on which sheet. In a name, Excel would take them
/// from the sheet of whoever reads it.
fn has_bare_cells(formula: &str) -> bool {
    let mut is_bare = false;
    if let Ok(read) = parse(&name_formula(formula)) {
        read.each(&mut |part| {
            is_bare |= matches!(&part.kind, Part::Area(Area { sheets: None, .. }));
        });
    }
    is_bare
}

/// Whether Excel can read a number format.
fn is_code(code: &str) -> bool {
    shortened(code, LONGEST_CODE).is_none() && NumberFormat::parse(code).is_ok()
}

/// What goes on paper, as far as the sheet reaches.
fn printed(own: &files::Print) -> Print {
    let on_sheet = |range: &&CellRange| range.end.row <= MAX_ROWS && range.end.col <= MAX_COLS;
    let lines = |text: &Option<String>, read: fn(&str) -> Option<u32>, most: u32| {
        let (a, b) = text.as_deref()?.split_once(':')?;
        let (a, b) = (read(a)?, read(b)?);
        (a >= 1 && a <= b && b <= most).then_some((a, b))
    };
    Print {
        areas: own.areas.iter().filter(on_sheet).copied().collect(),
        rows: lines(&own.rows, |text| text.parse().ok(), MAX_ROWS),
        cols: lines(&own.columns, sheet_model::address::col_number, MAX_COLS),
    }
}

/// Whether Excel can have a name. It keeps two for what it prints.
fn can_name(name: &str) -> bool {
    let is_kept = ["print_area", "print_titles"].contains(&&name.to_lowercase()[..]);
    !is_kept && is_name(name) && xl::utility::check_name(name).is_ok()
}

/// A value without a formula. Excel has no name for the errors that are only ours.
fn in_excel(value: CellValue) -> CellValue {
    match value {
        CellValue::Error { error } if !is_excels(error) => CellValue::error(ErrorCode::Name),
        other => other,
    }
}

fn is_excels(error: ErrorCode) -> bool {
    use ErrorCode::{Div0, Name, NotAvailable, Null, Num, Ref, Value};
    matches!(error, Null | Div0 | Value | Ref | Name | Num | NotAvailable)
}

/// Whether a point has no neighbour, so that a line does not reach it.
fn is_alone(drawn: &[bool], at: usize) -> bool {
    let is_on = |at: usize| drawn.get(at) == Some(&true);
    is_on(at) && !is_on(at + 1) && !at.checked_sub(1).is_some_and(is_on)
}

/// How dates stand along a chart in the file.
#[derive(Clone, Copy, PartialEq)]
enum Days {
    /// By their distance, as on the page.
    Apart,
    /// Evenly, as on the page.
    Even,
    /// Evenly, where the page has them by their distance.
    Lost,
}

/// Leaves out the ends set for an axis when they leave nothing between them and the values, from
/// `low` to `high`. `from_zero` says whether the axis starts at zero whatever they are.
fn fit(axis: &mut Axis, low: f64, high: f64, from_zero: bool) {
    // Without values there is nothing to compare with.
    if low > high {
        return;
    }
    let near = low.abs().min(high.abs());
    let far = low.abs().max(high.abs());
    let has_zero = from_zero || low * high <= 0.0 || far - near > far / 6.0;
    let (low, high) = if has_zero { (low.min(0.0), high.max(0.0)) } else { (low, high) };
    let is_past = if low < high {
        axis.min.unwrap_or(low) >= axis.max.unwrap_or(high)
    } else {
        // One value has room around it.
        axis.min.is_some_and(|min| min > low) || axis.max.is_some_and(|max| max < low)
    };
    if is_past {
        (axis.min, axis.max) = (None, None);
    }
}

/// Where a sign first stands outside the quotes of a sheet's name.
fn unquoted(text: &str, sign: char) -> Option<usize> {
    let mut is_inside = false;
    text.char_indices().find_map(|(at, c)| {
        is_inside ^= c == '\'';
        (c == sign && !is_inside).then_some(at)
    })
}

/// A text cut to `most` characters as Excel counts them, when it is longer.
pub fn shortened(text: &str, most: usize) -> Option<String> {
    if text.len() <= most || text.encode_utf16().count() <= most {
        return None;
    }
    let mut room = most - 1;
    let kept = text.chars().take_while(|c| {
        let fits = c.len_utf16() <= room;
        room = room.saturating_sub(c.len_utf16());
        fits
    });
    Some(kept.chain(['…']).collect())
}

/// A value as the comparison of a filter holds it.
fn in_filter(value: &CellValue) -> String {
    match value {
        CellValue::Number(n) => n.to_string(),
        CellValue::Text(text) => {
            let sign = |c| if "*?~".contains(c) { vec!['~', c] } else { vec![c] };
            text.chars().flat_map(sign).collect()
        }
        CellValue::Bool(yes) => yes.to_string().to_uppercase(),
        CellValue::Error { error } => error.to_string(),
        // How Excel writes an empty cell here.
        CellValue::Blank => " ".into(),
    }
}

/// A filter that Excel has as a comparison. A date without a time is the whole day.
fn comparison(filter: &files::PivotFilter) -> Option<Filter> {
    let one = |value: &FilterValue| match value {
        FilterValue::One(value) => Some(literal(value)),
        _ => None,
    };
    let (value, day) = one(&filter.value)?;
    let at = |value: &CellValue, days: f64| match value {
        CellValue::Number(n) => in_filter(&CellValue::Number(n + days)),
        _ => in_filter(value),
    };
    let from = |value: &CellValue| ("greaterThanOrEqual", at(value, 0.0));
    let to = |value: &CellValue, day: bool| match day {
        true => ("lessThan", at(value, 1.0)),
        false => ("lessThanOrEqual", at(value, 0.0)),
    };
    let above = |value: &CellValue, day: bool| match day {
        true => ("greaterThanOrEqual", at(value, 1.0)),
        false => ("greaterThan", at(value, 0.0)),
    };
    let (both, with) = match filter.op {
        Op::Greater => (false, vec![above(&value, day)]),
        Op::Less => (false, vec![("lessThan", at(&value, 0.0))]),
        Op::GreaterOrEqual => (false, vec![from(&value)]),
        Op::LessOrEqual => (false, vec![to(&value, day)]),
        Op::NotEqual if !day => (false, vec![("notEqual", at(&value, 0.0))]),
        Op::Between => {
            let (end, day) = one(filter.to.as_ref()?)?;
            (true, vec![from(&value), to(&end, day)])
        }
        Op::NotBetween => {
            let (end, day) = one(filter.to.as_ref()?)?;
            (false, vec![("lessThan", at(&value, 0.0)), above(&end, day)])
        }
        Op::Equal | Op::NotEqual => return None,
    };
    Some(Filter::Compare { both, with })
}

/// `B:D`, `2:9` or a single one of them.
fn band(band: &files::Band) -> Option<Band> {
    let (from, to) = band.range.split_once(':').unwrap_or((&band.range, &band.range));
    let place = |text: &str| text.parse().ok().or_else(|| col_number(text)).filter(|at| *at > 0);
    let (from, to) = (place(from.trim())?, place(to.trim())?);
    Some(Band {
        first: from.min(to),
        last: from.max(to),
        size: band.size,
        hidden: band.hidden || band.filtered,
        level: band.level.unwrap_or(0),
        collapsed: band.collapsed,
    })
}

type Size = (u32, u32);

/// The charts of a dashboard, with a cell and a size for each, to the right of its sheet's cells.
/// `there` is the charts that have a place of their own on the sheet, which are not repeated. Tiles
/// flow as on the page, and the ones that are cells already leave no space. A chart that would not be
/// seen, because the rows or columns after the cells are hidden, has no cell.
fn beside<'a>(
    dashboard: &'a files::Dashboard,
    sheet: &Sheet,
    there: &[(&str, CellPos, Size)],
) -> Vec<(&'a str, Option<CellPos>, Size)> {
    let rows = Lines::new(&sheet.rows, ROW, TALLEST, MAX_ROWS);
    let columns = Lines::new(&sheet.columns, COLUMN, WIDEST, MAX_COLS);
    let end = |(_, at, size): &(&str, CellPos, Size)| {
        let row = rows.after(at.row, f64::from(size.1)).unwrap_or(MAX_ROWS + 1);
        let col = columns.after(at.col, f64::from(size.0)).unwrap_or(MAX_COLS + 1);
        CellPos::new(row - 1, col - 1)
    };
    let merged = sheet.merges.iter().map(|range| range.end);
    let taken: Vec<CellPos> =
        sheet.cells.keys().copied().chain(merged).chain(there.iter().map(end)).collect();
    let used = |of: fn(&CellPos) -> u32| taken.iter().map(of).max().unwrap_or(0);
    let (column, row, space) = TILE;
    let size = |count: u32, one: f64| f64::from(count) * (one + space) - space;
    let whole = size(ACROSS, column);
    // Below the cells when there is no room beside them.
    let beside = columns.seen(used(|at| at.col) + 2);
    let beside = beside.filter(|left| columns.after(*left, whole).is_some());
    let first = match beside {
        Some(left) => rows.seen(1).map(|top| CellPos::new(top, left)),
        None => {
            rows.seen(used(|at| at.row) + 2).zip(columns.seen(1)).map(|(r, c)| CellPos::new(r, c))
        }
    };
    let room = first.map_or(0.0, |at| columns.room(at.col, whole));
    let mut out = Vec::new();
    // The columns of the grid a line has used, where its next chart starts, and where the next line
    // does. Each starts after the real end of the one before, whatever the size of the cells.
    let (mut x, mut next, mut below) = (0, first, first.map(|at| at.row));
    for tile in dashboard.tiles.iter().filter_map(Item::known) {
        let files::TileKind::Chart { chart, .. } = &tile.kind else { continue };
        if there.iter().any(|one| one.0 == chart) {
            continue;
        }
        let across = tile.width.unwrap_or(6).clamp(1, ACROSS);
        let width = size(across, column).min(room);
        let height = size(tile.height.unwrap_or(5).max(1), row);
        let fits = |at: CellPos| columns.after(at.col, width).is_some();
        if x + across > ACROSS || !next.is_some_and(fits) {
            (x, next) = (0, below.zip(first).map(|(row, first)| CellPos::new(row, first.col)));
        }
        let place = next.filter(|at| rows.after(at.row, height).is_some());
        out.push((chart.as_str(), place, (width as u32, height as u32)));
        let Some(at) = place else { continue };
        x += across;
        next = columns.after(at.col, width + space).map(|col| CellPos::new(at.row, col));
        below = below.max(rows.after(at.row, height + space)).filter(|_| {
            // Without room for the space after it, nothing goes below this one either.
            rows.after(at.row, height + space).is_some()
        });
    }
    out
}

/// The rows or the columns of a sheet, with their sizes.
struct Lines<'a> {
    bands: &'a [Band],
    /// The first and the last line of each closed group.
    closed: Vec<(u32, u32)>,
    usual: f64,
    /// The largest that Excel allows.
    most: f64,
    last: u32,
}

impl<'a> Lines<'a> {
    fn new(bands: &'a [Band], usual: f64, most: f64, last: u32) -> Self {
        let closed = groups(bands).into_iter().filter(|(_, _, is_closed)| *is_closed);
        let closed = closed.map(|(first, last, _)| (first, last)).collect();
        Self { bands, closed, usual, most, last }
    }

    fn size(&self, at: u32) -> f64 {
        let on = self.bands.iter().filter(|band| (band.first..=band.last).contains(&at));
        let hidden = on.clone().any(|band| band.hidden)
            || self.closed.iter().any(|(first, last)| (*first..=*last).contains(&at));
        if hidden {
            0.0
        } else {
            on.filter_map(|band| band.size).next_back().unwrap_or(self.usual).min(self.most)
        }
    }

    /// The first one from `from` on that is not hidden.
    fn seen(&self, from: u32) -> Option<u32> {
        (from..=self.last).find(|at| self.size(*at) > 0.0)
    }

    /// The first one that starts at least `distance` pixels after the start of `from`. Nothing when
    /// the sheet ends or hides the rest before that.
    fn after(&self, from: u32, distance: f64) -> Option<u32> {
        let mut gone = 0.0;
        for at in from..=self.last {
            if gone >= distance {
                return Some(at);
            }
            gone += self.size(at);
        }
        (gone >= distance).then_some(self.last + 1)
    }

    /// How many pixels there are from the start of `from` on, up to `most`.
    fn room(&self, from: u32, most: f64) -> f64 {
        let mut room = 0.0;
        for at in from..=self.last {
            room += self.size(at);
            if room >= most {
                return most;
            }
        }
        room
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_are_told_from_words_that_start_like_a_month() {
        for text in ["Mar 2027", "March 5, 2027 10:00 AM", "sept-3", "May 1 9:30 p"] {
            assert!(is_month(text), "{text}");
        }
        for text in ["Market 2", "Decline 10%", "March", "Mar 3 regions", "Ma 2"] {
            assert!(!is_month(text), "{text}");
        }
    }
}
