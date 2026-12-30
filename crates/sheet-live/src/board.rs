//! A sheet as a dashboard: what every tile and filter shows, read from the cells. The page and
//! Claude's `look` lay it out; nothing here knows about pixels.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sheet_chart::ChartData;
use sheet_kit::Theme;
use sheet_model::cells::{CellLine, Content};
use sheet_model::entry::Locale;
use sheet_model::files::{
    Chart, Compare, Control, Dashboard, Difference, Filter, Good, Item, Sort, Tile, TileKind, Words,
};
use sheet_model::formula::unescaped_column;
use sheet_model::numfmt::NumberFormat;
use sheet_model::{CellPos, CellRange, CellValue, Color, Date, ErrorCode};

use crate::chart;
use crate::controls::{self, ControlView, PresetView};
use crate::session::{Draft, Refused, Session};
use crate::sparks::Drawn;
use crate::target::{self, Target};

/// What a choice says when nothing is chosen.
pub const ALL: &str = "All";

/// The most options a choice offers, and the most rows a table tile sends to the page.
const MOST_OPTIONS: usize = 500;
const MOST_ROWS: usize = 2_000;

/// What a person asked of the tiles that is not part of the workbook.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Asked {
    /// The order of a table, by its tile.
    pub sorts: BTreeMap<String, Order>,
    /// The tables that show all their rows.
    pub all: BTreeSet<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Order {
    pub column: String,
    #[serde(default)]
    pub descending: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Board {
    /// The sheet's id.
    pub id: String,
    /// Its own, or else the sheet's name.
    pub title: String,
    /// Why its own title is not there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title_problem: Option<String>,
    pub subtitle: Option<Said>,
    pub takeaway: Option<Said>,
    pub filters: Vec<FilterView>,
    pub controls: Vec<ControlView>,
    pub presets: Vec<PresetView>,
    pub tiles: Vec<TileView>,
    /// What is wrong with the dashboard as a whole, as sentences.
    pub problems: Vec<String>,
}

/// Words, and the cell they come from.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Said {
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cell: Option<String>,
    /// Why the words cannot be shown.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FilterView {
    /// The cell it writes, which names the filter as well.
    pub cell: String,
    pub label: String,
    pub control: Control,
    /// The option chosen, `TRUE` or `FALSE`, or the first day.
    pub value: String,
    /// The last day.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    /// Without `All`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    /// How many options there are beside those listed.
    #[serde(skip_serializing_if = "is_zero")]
    pub more: usize,
    /// The first and last day in the filtered column.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub span: Option<(String, String)>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

pub(crate) fn is_zero(n: &usize) -> bool {
    *n == 0
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TileView {
    pub id: String,
    pub width: u32,
    /// In rows. None for a tile as high as its words.
    pub height: Option<u32>,
    pub title: Option<Said>,
    /// The ranges behind it, to explain or to go to.
    pub cells: Vec<String>,
    /// Why there is nothing to show, or not all of it.
    pub problem: Option<String>,
    /// Whether values are still on their way.
    pub waiting: bool,
    #[serde(flatten)]
    pub shows: Shows,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Shows {
    Kpi {
        /// None when the cell holds no value to show.
        value: Option<String>,
        compare: Option<Compared>,
        trend: Vec<CellValue>,
    },
    Chart {
        chart: String,
        /// The filter that a click on one of its marks sets, by its cell.
        #[serde(skip_serializing_if = "Option::is_none")]
        filter: Option<String>,
        /// The option of that filter that each category is, in order.
        #[serde(skip_serializing_if = "Vec::is_empty")]
        picks: Vec<Option<String>>,
        /// The page asks for the picture instead.
        #[serde(skip)]
        spec: Option<Box<Chart>>,
        #[serde(skip)]
        data: ChartData,
    },
    Table(TableView),
    Note {
        text: Said,
    },
    /// A kind of tile that a newer version made.
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Compared {
    pub text: String,
    pub label: String,
    /// The other value, as its cell shows it.
    pub other: String,
    pub way: Way,
    /// None when a change is neither good nor bad.
    pub good: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Way {
    Up,
    Down,
    Same,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct TableView {
    pub columns: Vec<ColumnView>,
    pub rows: Vec<Vec<String>>,
    /// How many rows match the filters, shown or not.
    pub total: usize,
    pub sort: Option<Order>,
    /// The colours of its small charts, by the names they have there, for the page's two themes.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub colors: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ColumnView {
    pub name: String,
    /// Whether its values are numbers other than dates, which line up on the right.
    pub number: bool,
    /// The filter that a click on one of its values sets, by its cell.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filter: Option<String>,
    /// The option of that filter that the value in each row is.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub picks: Vec<Option<String>>,
    /// The small chart that stands in place of the text of each row, when there are any.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sparks: Vec<Option<Drawn>>,
}

pub(crate) fn file(session: &Session, id: &str) -> Result<Dashboard, Refused> {
    let parts = &session.files().parts;
    let file = parts.get(&format!("dashboards/{id}.json")).filter(|_| session.index(id).is_some());
    let file = file.ok_or_else(|| {
        Refused(format!("The sheet `{}` has no dashboard.", session.sheet_name(id)))
    })?;
    serde_json::from_value(file.clone())
        .map_err(|e| Refused(format!("dashboards/{id}.json cannot be read: {e}.")))
}

/// Whether a sheet shows as a dashboard.
pub fn has(session: &Session, id: &str) -> bool {
    session.files().parts.contains_key(&format!("dashboards/{id}.json"))
}

/// Everything the dashboard of a sheet shows.
pub fn board(session: &Session, id: &str, asked: &Asked) -> Result<Board, Refused> {
    let file = file(session, id)?;
    let said = |words: &Option<Words>| words.as_ref().map(|words| said(session, words));
    let filters = held(session, &file);
    let mut problems = Vec::new();
    if filters.len() < file.filters.len() {
        problems.push("A filter cannot be read. A newer version may have made it.".to_string());
    }
    let knobs = controls::read(session, &file);
    if knobs.len() < file.controls.len() {
        problems.push("A control cannot be read. A newer version may have made it.".to_string());
    }
    let tiles = file.tiles.iter().enumerate().map(|(at, item)| match item {
        Item::Known(tile) => tile_view(session, tile, &filters, asked),
        Item::Unknown(value) => unknown(value, at),
    });
    let title = said(&file.title).unwrap_or_default();
    let own = Some(title.text).filter(|text| !text.trim().is_empty());
    Ok(Board {
        id: id.to_string(),
        title: own.unwrap_or_else(|| session.sheet_name(id).to_string()),
        title_problem: title.problem.map(|why| format!("The title: {why}")),
        subtitle: said(&file.subtitle),
        takeaway: said(&file.takeaway),
        tiles: tiles.collect(),
        filters: filters.into_iter().map(|f| f.view).collect(),
        presets: controls::presets(session, &knobs),
        controls: knobs.into_iter().map(|knob| knob.view).collect(),
        problems,
    })
}

fn held(session: &Session, file: &Dashboard) -> Vec<Held> {
    file.filters.iter().filter_map(Item::known).map(|f| Held::read(session, f)).collect()
}

fn unknown(value: &Value, at: usize) -> TileView {
    let id = value.get("id").and_then(Value::as_str);
    TileView {
        id: id.map_or_else(|| format!("tile-{}", at + 1), str::to_string),
        width: 6,
        height: Some(2),
        title: None,
        cells: Vec::new(),
        problem: Some("This tile cannot be read. A newer version may have made it.".into()),
        waiting: false,
        shows: Shows::Unknown,
    }
}

fn address(session: &Session, at: &Target) -> String {
    session.address(&at.sheet, at.range)
}

pub(crate) fn said(session: &Session, words: &Words) -> Said {
    let Some(cell) = words.cell() else {
        let text = chart::words(session, words).unwrap_or_default();
        return Said { text, ..Said::default() };
    };
    match target::resolve(session, cell) {
        Ok(at) => {
            let cell = Target { range: CellRange::cell(at.range.start), sheet: at.sheet };
            let value = session.value(&cell.sheet, cell.range.start);
            let bad = trouble(&value);
            Said {
                text: match bad {
                    Some(_) => String::new(),
                    None => session.shown(&cell.sheet, cell.range.start).text,
                },
                cell: Some(address(session, &cell)),
                problem: bad,
            }
        }
        Err(why) => Said { problem: Some(why.0), ..Said::default() },
    }
}

/// Why a value cannot be shown, as a sentence.
fn trouble(value: &CellValue) -> Option<String> {
    let CellValue::Error { error } = value else { return None };
    Some(match error {
        ErrorCode::NotAvailable => "There is no value for this choice.".into(),
        ErrorCode::GettingData => "Still calculating.".into(),
        ErrorCode::Unsupported => "This formula cannot be calculated here.".into(),
        _ => format!("Its cell shows {}.", crate::read::plain(value)),
    })
}

fn waits(value: &CellValue) -> bool {
    *value == CellValue::error(ErrorCode::GettingData)
}

// ---- filters

/// A filter with what is chosen.
struct Held {
    view: FilterView,
    /// The columns it filters: the table's name in lowercase, and the column's.
    columns: Vec<(String, String)>,
    /// The texts of its options, by what a formula takes for the same value.
    texts: HashMap<String, String>,
    rule: Rule,
}

/// Which values pass.
enum Rule {
    Everything,
    Is(CellValue),
    True,
    /// From the start of the first day to the end of the last.
    Between(f64, f64),
}

impl Rule {
    fn passes(&self, value: &CellValue) -> bool {
        match (self, value) {
            (Self::Everything, _) => true,
            (Self::Is(option), _) => same(option, value),
            (Self::True, value) => *value == CellValue::Bool(true),
            (Self::Between(from, before), CellValue::Number(n)) => (*from..*before).contains(n),
            (Self::Between(..), _) => false,
        }
    }
}

/// One text for every value that [`same`] takes for this one.
fn key(value: &CellValue) -> String {
    match value {
        // Zero has two signs.
        CellValue::Number(n) => format!("{:x}", (n + 0.0).to_bits()),
        CellValue::Text(text) => format!("\"{}", text.to_lowercase()),
        other => crate::read::plain(other),
    }
}

/// Whether a formula such as `SUMIFS` takes two values for the same.
pub(crate) fn same(a: &CellValue, b: &CellValue) -> bool {
    match (a, b) {
        (CellValue::Text(a), CellValue::Text(b)) => a.to_lowercase() == b.to_lowercase(),
        _ => a == b,
    }
}

/// The table and the column that `Stations[Region]` names, in lowercase.
fn column(text: &str) -> Option<(String, String)> {
    let (table, column) = text.trim().strip_suffix(']')?.split_once('[')?;
    Some((table.trim().to_lowercase(), unescaped_column(column).to_lowercase()))
}

/// The one cell a filter writes.
fn one_cell(session: &Session, text: &str) -> Result<Target, Refused> {
    let at = target::resolve(session, text)?;
    if at.range.start != at.range.end {
        return Err(Refused(format!("A filter writes one cell, and `{text}` is several.")));
    }
    Ok(at)
}

/// Whether nothing is chosen: a blank cell, or a formula that gives an empty text.
fn unset(value: &CellValue) -> bool {
    match value {
        CellValue::Blank => true,
        CellValue::Text(text) => text.is_empty(),
        _ => false,
    }
}

fn day(value: &CellValue) -> Option<String> {
    let CellValue::Number(n) = value else { return None };
    Date::from_serial(n.floor()).map(|date| date.to_string())
}

impl Held {
    fn read(session: &Session, filter: &Filter) -> Self {
        let mut problem = None;
        let mut cell = |text: &str| match one_cell(session, text) {
            Ok(at) => (address(session, &at), session.value(&at.sheet, at.range.start), at),
            Err(why) => {
                problem = Some(why.0);
                let nowhere = CellRange::cell(CellPos::new(1, 1));
                let at = Target { sheet: String::new(), range: nowhere };
                (text.to_string(), CellValue::Blank, at)
            }
        };
        let (at, value, place) = cell(&filter.cell);
        let last = filter.to.as_deref().map(|to| cell(to).1).unwrap_or_default();
        // A column that is gone is said here, and not by each table that would follow the filter.
        let gone = |column: &String| chart::cells(session, column).err().map(|why| why.0);
        let problem = problem.or_else(|| filter.columns.iter().find_map(gone));
        let mut view = FilterView {
            cell: at,
            label: filter.label.as_ref().map(|l| said(session, l).text).unwrap_or_default(),
            control: filter.control,
            value: String::new(),
            to: None,
            options: Vec::new(),
            more: 0,
            span: None,
            problem,
        };
        if view.label.is_empty() {
            view.label = filter.columns.first().and_then(|c| c.split_once('[')).map_or_else(
                || view.cell.clone(),
                |(_, column)| column.trim_end_matches(']').to_string(),
            );
        }
        let mut texts = HashMap::new();
        let rule = match filter.control {
            Control::Choice => {
                let options = options(session, filter).unwrap_or_else(|why| {
                    view.problem.get_or_insert(why.0);
                    Vec::new()
                });
                let shown = session.shown(&place.sheet, place.range.start).text;
                let rule = if shown.is_empty() || shown.eq_ignore_ascii_case(ALL) {
                    view.value = ALL.into();
                    Rule::Everything
                } else if let Some(option) = options.iter().find(|o| same(&o.value, &value)) {
                    // The cell can have another format than the column.
                    view.value.clone_from(&option.text);
                    Rule::Is(option.value.clone())
                } else {
                    view.problem.get_or_insert(format!("`{shown}` is not one of the options."));
                    view.value = shown;
                    Rule::Everything
                };
                view.options = options.iter().map(|option| option.text.clone()).collect();
                view.more = cut(&mut view.options, &view.value);
                for option in options {
                    texts.entry(key(&option.value)).or_insert(option.text);
                }
                rule
            }
            Control::Toggle => {
                let on = value == CellValue::Bool(true);
                if !matches!(value, CellValue::Bool(_)) && !unset(&value) {
                    view.problem.get_or_insert("Its cell holds neither TRUE nor FALSE.".into());
                }
                view.value = if on { "TRUE" } else { "FALSE" }.into();
                if on { Rule::True } else { Rule::Everything }
            }
            Control::Dates => {
                view.span = days(session, filter);
                view.value = day(&value).unwrap_or_default();
                view.to = Some(day(&last).unwrap_or_default());
                let mut end = |value: &CellValue| match value {
                    CellValue::Number(n) => Some(n.floor()),
                    value => {
                        if !unset(value) {
                            let why = "One of its cells does not hold a date.";
                            view.problem.get_or_insert(why.into());
                        }
                        None
                    }
                };
                match (end(&value), end(&last)) {
                    (None, None) => Rule::Everything,
                    (Some(from), Some(to)) if from > to => {
                        view.problem.get_or_insert("The first day is after the last.".into());
                        Rule::Everything
                    }
                    (from, to) => {
                        Rule::Between(from.unwrap_or(f64::MIN), to.map_or(f64::MAX, |to| to + 1.0))
                    }
                }
            }
        };
        // A wrong filter hides nothing.
        let rule = if view.problem.is_some() { Rule::Everything } else { rule };
        Self {
            view,
            columns: filter.columns.iter().filter_map(|c| column(c)).collect(),
            texts,
            rule,
        }
    }
}

/// Leaves as many options as a page lists, and says how many more there are. The one that is chosen can
/// always be seen.
pub(crate) fn cut(options: &mut Vec<String>, chosen: &str) -> usize {
    let more = options.len().saturating_sub(MOST_OPTIONS);
    if more > 0 {
        let at = options.iter().position(|option| option == chosen);
        if let Some(at) = at.filter(|at| *at >= MOST_OPTIONS) {
            options.swap(at, MOST_OPTIONS - 1);
        }
        options.truncate(MOST_OPTIONS);
    }
    more
}

/// What a choice can be set to.
pub(crate) struct Choice {
    /// As its cell shows it, or exactly when others look the same.
    pub text: String,
    pub value: CellValue,
    /// Whether its number is a day.
    pub dated: bool,
}

/// The options of a choice, all of them.
fn options(session: &Session, filter: &Filter) -> Result<Vec<Choice>, Refused> {
    let source = filter.options.as_ref().or(filter.columns.first());
    let source = source.ok_or_else(|| {
        Refused("This choice needs `columns` or `options` to choose from.".into())
    })?;
    // A list that someone made keeps its order.
    let mut found = listed(session, source, |text| !text.eq_ignore_ascii_case(ALL))?;
    if filter.options.is_none() {
        found.sort_by(|a, b| compare(&a.value, &b.value));
    }
    Ok(found)
}

/// The values in some cells to choose from, each once.
pub(crate) fn listed(
    session: &Session,
    source: &str,
    takes: impl Fn(&str) -> bool,
) -> Result<Vec<Choice>, Refused> {
    let at = chart::cells(session, source)?;
    let mut seen = HashSet::new();
    let mut found = Vec::new();
    for pos in chart::each(session, &at)? {
        let value = session.value(&at.sheet, pos);
        if matches!(value, CellValue::Blank | CellValue::Error { .. }) {
            continue;
        }
        let shown = session.shown(&at.sheet, pos).text;
        if !shown.is_empty()
            && takes(&shown)
            && seen.insert(crate::read::plain(&value).to_lowercase())
        {
            let code = chart::code_at(session, &at.sheet, pos);
            let format = code.and_then(|code| NumberFormat::parse(&code).ok());
            let dated = format.is_some_and(|format| format.is_date());
            found.push(Choice { text: shown, value, dated });
        }
    }
    apart(&mut found);
    Ok(found)
}

/// Gives options that look the same their exact texts: days that all read `Jan 2026` get their dates.
pub(crate) fn apart(found: &mut [Choice]) {
    let mut times: HashMap<String, usize> = HashMap::new();
    for option in found.iter() {
        *times.entry(option.text.to_lowercase()).or_default() += 1;
    }
    for option in found {
        if times[&option.text.to_lowercase()] > 1 {
            option.text = exactly(option);
        }
    }
}

/// A value as text that leaves nothing of it out: a date with its time, a number with its digits.
fn exactly(Choice { value, dated, .. }: &Choice) -> String {
    let format = |code: &str| NumberFormat::parse(code).ok();
    let CellValue::Number(n) = value else { return crate::read::plain(value) };
    let code = if n.fract() == 0.0 { "yyyy-mm-dd" } else { "yyyy-mm-dd hh:mm:ss" };
    match format(code).filter(|_| *dated) {
        Some(format) => format.show(value).text,
        None => crate::read::plain(value),
    }
}

/// The first and last day of the column that a filter of dates is about.
fn days(session: &Session, filter: &Filter) -> Option<(String, String)> {
    let (values, _) = chart::values(session, filter.columns.first()?).ok()?;
    let mut ends: Option<(f64, f64)> = None;
    for value in &values {
        if let CellValue::Number(n) = value {
            let (lo, hi) = ends.unwrap_or((*n, *n));
            ends = Some((lo.min(*n), hi.max(*n)));
        }
    }
    let (lo, hi) = ends?;
    Some((day(&CellValue::Number(lo))?, day(&CellValue::Number(hi))?))
}

/// What setting a filter or a control writes.
#[derive(Clone, Debug, PartialEq)]
pub enum Write {
    Cell(Target, Content),
    /// What Reset puts back for the control at this place in a dashboard's file.
    Start {
        path: String,
        control: usize,
        value: Value,
    },
}

/// For values that are written in full, as a file and a dashboard have them. Nobody typed them, so no
/// date is without its year.
pub(crate) const IN_FULL: Locale = Locale { year: 2000, day_first: false, decimal_comma: false };

/// What sets a filter to a value that is written in full.
pub fn choose(
    session: &Session,
    id: &str,
    filter: &str,
    value: &Value,
) -> Result<Vec<Write>, Refused> {
    choose_typed(session, id, filter, value, IN_FULL)
}

/// What sets a filter or a control. A control's `value` is described at [`controls::set`]. A filter's is an option or `All`,
/// `{"from": "2027-01-01", "to": "2027-03-31"}`, where an empty end is open and `All` opens both, or true or false.
pub fn choose_typed(
    session: &Session,
    id: &str,
    filter: &str,
    value: &Value,
    locale: Locale,
) -> Result<Vec<Write>, Refused> {
    let file = file(session, id)?;
    let lower = filter.trim().to_lowercase();
    let place = |text: &str| one_cell(session, text).ok().map(|at| address(session, &at));
    // Its label or its cell first, since another filter's column can have the same name.
    let named = |f: &&Filter| {
        let label = f.label.as_ref().map(|l| said(session, l).text.to_lowercase());
        label.is_some_and(|label| label == lower)
            || f.cell.to_lowercase() == lower
            || place(&f.cell).is_some_and(|at| at.to_lowercase() == lower)
    };
    let about = |f: &&Filter| {
        f.columns
            .iter()
            .any(|c| c.to_lowercase() == lower || column(c).is_some_and(|(_, name)| name == lower))
    };
    let filters = || file.filters.iter().filter_map(Item::known).filter(|_| !lower.is_empty());
    let found = filters().find(named);
    let knobs = controls::read(session, &file);
    if found.is_none()
        && let Some(knob) = knobs.iter().find(|knob| knob.is_named(&lower))
    {
        return controls::set(session, id, knob, value, locale);
    }
    let Some(found) = found.or_else(|| filters().find(about)) else {
        let mut all: Vec<String> = held(session, &file).into_iter().map(|f| f.view.label).collect();
        let what = if knobs.is_empty() { ["filter", "filters"] } else { ["control", "controls"] };
        all.extend(knobs.into_iter().map(|knob| knob.view.label));
        return Err(Refused(match all.is_empty() {
            true => "This dashboard has no filters.".into(),
            false => format!(
                "There is no {} `{filter}`. The {} are {}.",
                what[0],
                what[1],
                all.join(", ")
            ),
        }));
    };
    let at = one_cell(session, &found.cell)?;
    match found.control {
        Control::Toggle => match value {
            Value::Bool(on) => Ok(vec![Write::Cell(at, Content::Bool(*on))]),
            _ => Err(Refused(format!("`{filter}` is on or off, so its value is true or false."))),
        },
        Control::Choice => {
            let text = match value {
                Value::String(text) => text.clone(),
                Value::Number(n) => n.to_string(),
                _ => return Err(Refused(format!("`{filter}` takes one of its options."))),
            };
            if text.trim().is_empty() || text.trim().eq_ignore_ascii_case(ALL) {
                return Ok(vec![Write::Cell(at, Content::Text(ALL.into()))]);
            }
            let options = options(session, found)?;
            let trimmed = |text: &str| text.trim().to_lowercase();
            let exact = options.iter().find(|o| o.text == text);
            let near = || options.iter().find(|o| trimmed(&o.text) == trimmed(&text));
            let Some(Choice { text: shown, value, .. }) = exact.or_else(near) else {
                let list: Vec<&str> = options.iter().take(20).map(|o| o.text.as_str()).collect();
                return Err(Refused(format!(
                    "`{text}` is not one of the options of `{filter}`: {ALL}, {}{}.",
                    list.join(", "),
                    if options.len() > 20 { ", and more" } else { "" }
                )));
            };
            // The value itself, so that a formula that compares with the column finds it.
            Ok(vec![Write::Cell(at, typed(value, shown))])
        }
        Control::Dates => {
            let nothing = |value: &Value| match value {
                Value::Null => true,
                Value::String(text) => {
                    text.trim().is_empty() || text.trim().eq_ignore_ascii_case(ALL)
                }
                _ => false,
            };
            // An end that is there and empty is open. One that is missing may be a slip.
            let read = |key: &str| -> Result<Option<Date>, Refused> {
                let end = value.get(key);
                if nothing(value) || end.is_some_and(nothing) {
                    return Ok(None);
                }
                let text = end.and_then(Value::as_str).unwrap_or_default();
                text.parse::<Date>().map(Some).map_err(|_| {
                    Refused(format!(
                        "`{filter}` takes {{\"from\": \"2027-01-01\", \"to\": \"2027-03-31\"}}, and `{key}` \
                         is not a date."
                    ))
                })
            };
            let to = found
                .to
                .as_deref()
                .ok_or_else(|| Refused(format!("`{filter}` has no `to` cell for its last day.")))?;
            let (first, last) = (read("from")?, read("to")?);
            if let (Some(first), Some(last)) = (first, last)
                && first.serial() > last.serial()
            {
                return Err(Refused("The first day is after the last.".into()));
            }
            let write = |day: Option<Date>| day.map_or(Content::Blank, Content::Date);
            let last = Write::Cell(one_cell(session, to)?, write(last));
            Ok(vec![Write::Cell(at, write(first)), last])
        }
    }
}

/// An option as a cell holds it.
pub(crate) fn typed(value: &CellValue, shown: &str) -> Content {
    match value {
        CellValue::Number(n) => Content::Number(*n),
        CellValue::Bool(b) => Content::Bool(*b),
        CellValue::Text(text) => Content::Text(text.as_str().into()),
        _ => Content::Text(shown.into()),
    }
}

/// Writes what [`choose`] gives. The cells keep their looks.
pub fn write(draft: &mut Draft, chosen: Vec<Write>) {
    for write in chosen {
        let (at, content) = match write {
            Write::Cell(at, content) => (at, content),
            Write::Start { path, control, value } => {
                let controls = draft.part(&path).get_mut("controls").and_then(Value::as_array_mut);
                let control = controls.and_then(|all| all.get_mut(control)?.as_object_mut());
                if let Some(control) = control {
                    control.insert("start".into(), value);
                }
                continue;
            }
        };
        let Some(sheet) = draft.sheet(&at.sheet) else { continue };
        let line = sheet.at(at.range.start).unwrap_or_else(|| CellLine::new(Content::Blank));
        sheet.put(at.range.start, Some(CellLine { content, ..line }));
    }
}

// ---- tiles

/// What one tile shows.
pub(crate) fn tile(session: &Session, file: &Dashboard, tile: &Tile, asked: &Asked) -> TileView {
    tile_view(session, tile, &held(session, file), asked)
}

/// How many rows a table tile shows at most.
pub(crate) fn most_rows(tile: &Tile, asked: &Asked) -> usize {
    match tile.kind {
        TileKind::Table { rows: Some(rows), .. } if !asked.all.contains(&tile.id) => {
            (rows as usize).clamp(1, MOST_ROWS)
        }
        TileKind::Table { .. } if !asked.all.contains(&tile.id) => 100,
        _ => MOST_ROWS,
    }
}

fn tile_view(session: &Session, tile: &Tile, filters: &[Held], asked: &Asked) -> TileView {
    let (width, height) = match tile.kind {
        TileKind::Kpi { .. } => (3, Some(2)),
        TileKind::Chart { .. } | TileKind::Table { .. } => (6, Some(5)),
        TileKind::Note { .. } => (12, None),
    };
    let mut view = TileView {
        id: tile.id.clone(),
        width: tile.width.unwrap_or(width).clamp(1, 12),
        height: tile.height.map(|h| h.clamp(1, 12)).or(height),
        title: tile.title.as_ref().map(|title| said(session, title)),
        cells: Vec::new(),
        problem: None,
        waiting: false,
        shows: Shows::Unknown,
    };
    let shows = match &tile.kind {
        TileKind::Kpi { value, format, compare, good, trend } => kpi(
            session,
            &mut view,
            value,
            format.as_deref(),
            compare.as_ref(),
            *good,
            trend.as_deref(),
        ),
        TileKind::Chart { chart } => chart_tile(session, &mut view, chart, filters),
        TileKind::Table { source, columns, sort, .. } => {
            let most = most_rows(tile, asked);
            let order = asked.sorts.get(&tile.id);
            match rows_of(session, source, columns, sort.as_ref(), order, filters) {
                Ok(found) => {
                    view.cells = vec![address(session, &found.at)];
                    view.waiting = found.waiting;
                    view.problem.clone_from(&found.problem);
                    if found.rows.is_empty() {
                        view.problem = Some(match found.any {
                            true => "No rows match the filters.".into(),
                            false => "There are no rows yet.".into(),
                        });
                    }
                    Shows::Table(found.view(session, most, filters))
                }
                Err(why) => {
                    view.problem = Some(why.0);
                    Shows::Table(TableView::default())
                }
            }
        }
        TileKind::Note { text } => {
            let text = said(session, text);
            view.cells.extend(text.cell.clone());
            view.problem.clone_from(&text.problem);
            Shows::Note { text }
        }
    };
    view.shows = shows;
    view
}

fn kpi(
    session: &Session,
    view: &mut TileView,
    value: &str,
    format: Option<&str>,
    against: Option<&Compare>,
    good: Option<Good>,
    trend: Option<&str>,
) -> Shows {
    let nothing = Shows::Kpi { value: None, compare: None, trend: Vec::new() };
    let at = match target::resolve(session, value) {
        Ok(at) => Target { range: CellRange::cell(at.range.start), sheet: at.sheet },
        Err(why) => {
            view.problem = Some(why.0);
            return nothing;
        }
    };
    view.cells = vec![address(session, &at)];
    let pos = at.range.start;
    let number = session.value(&at.sheet, pos);
    view.waiting = waits(&number);
    view.problem = match &number {
        CellValue::Blank => Some("Its cell is empty.".into()),
        value => trouble(value),
    };
    if view.problem.is_some() {
        return nothing;
    }
    let named = format.and_then(|name| chart::code(session, name));
    let code = named.or_else(|| chart::code_at(session, &at.sheet, pos));
    let format = NumberFormat::parse(code.as_deref().unwrap_or("General"))
        .unwrap_or_else(|_| NumberFormat::parse("General").expect("this format is one that reads"));
    let compare =
        against.and_then(|against| match compared(session, &number, &format, against, good) {
            Ok(compared) => Some(compared),
            Err(why) => {
                view.problem = Some(why.0);
                None
            }
        });
    let trend = match trend.map(|trend| chart::values(session, trend)).transpose() {
        Ok(trend) => trend.unwrap_or_default().0,
        Err(why) => {
            view.problem = Some(why.0);
            Vec::new()
        }
    };
    Shows::Kpi { value: Some(format.show(&number).text), compare, trend }
}

fn compared(
    session: &Session,
    value: &CellValue,
    format: &NumberFormat,
    against: &Compare,
    good: Option<Good>,
) -> Result<Compared, Refused> {
    let at = target::resolve(session, &against.to)?;
    let other = session.value(&at.sheet, at.range.start);
    let label = against.label.as_ref().map(|l| said(session, l).text).unwrap_or_default();
    let cannot = |why: &str| Refused(format!("It cannot be compared: {why}"));
    let (CellValue::Number(a), CellValue::Number(b)) = (value, &other) else {
        return Err(cannot(
            match trouble(&other) {
                Some(why) => why,
                None => "both cells need a number.".into(),
            }
            .as_str(),
        ));
    };
    let shown = |n: f64| format.show(&CellValue::Number(n)).text;
    let change = a - b;
    let show = against.show.unwrap_or(Difference::Percent);
    let size = match show {
        Difference::Percent if *b == 0.0 => {
            return Err(cannot("the other value is zero, so there is no change in percent."));
        }
        Difference::Percent => percent(change.abs() / b.abs()),
        // The difference between two percentages is not a percentage of anything.
        Difference::Change if format.is_percent() => points(change.abs()),
        _ => shown(change.abs()),
    };
    // A change too small to show is none.
    let none = !size.chars().any(|c| ('1'..='9').contains(&c));
    let way = match change {
        _ if none => Way::Same,
        c if c > 0.0 => Way::Up,
        _ => Way::Down,
    };
    let sign = match way {
        Way::Up => "+",
        Way::Down => "\u{2212}",
        Way::Same => "",
    };
    let other = shown(*b);
    Ok(Compared {
        text: if show == Difference::Value { other.clone() } else { format!("{sign}{size}") },
        label,
        other,
        way,
        good: good.filter(|_| way != Way::Same).map(|good| (good == Good::Up) == (way == Way::Up)),
    })
}

fn percent(share: f64) -> String {
    let percent = share * 100.0;
    if percent >= 100.0 { format!("{percent:.0}%") } else { format!("{percent:.1}%") }
}

fn points(share: f64) -> String {
    format!("{:.1} pts", share * 100.0)
}

fn chart_tile(session: &Session, view: &mut TileView, id: &str, filters: &[Held]) -> Shows {
    let spec = match chart::spec(session, id) {
        Ok(spec) => spec,
        Err(why) => {
            let is_there = session.files().parts.contains_key(&format!("charts/{id}.json"));
            // While a dashboard is built, its layout shows before its charts are made.
            let why = if is_there { why.0 } else { "There is no chart here.".into() };
            view.problem = Some(why);
            let data = ChartData::default();
            return Shows::Chart {
                chart: id.into(),
                filter: None,
                picks: Vec::new(),
                spec: None,
                data,
            };
        }
    };
    let (data, problems) = chart::data(session, &spec);
    view.problem = problems.into_iter().next();
    let series = spec.series.iter().flat_map(|s| std::iter::once(&s.values).chain(&s.x));
    // The numbers come first: they are what someone who asks about a chart wants to see.
    let ranges = series.chain(&spec.categories);
    view.cells = ranges
        .filter_map(|text| Some(address(session, &chart::cells(session, text).ok()?)))
        .collect();
    view.waiting = data.series.iter().flat_map(|s| &s.values).any(waits);
    if view.title.is_none() {
        view.title = spec.title.clone().map(|text| Said { text, ..Said::default() });
    }
    let (filter, picks) = chart_filter(session, &spec, filters).unzip();
    let (picks, spec) = (picks.unwrap_or_default(), Some(Box::new(spec)));
    Shows::Chart { chart: id.into(), filter, picks, spec, data }
}

/// The one choice that a chart's categories are values of: they are its column, or the chart's formulas
/// look them up in it, as `SUMIFS(…,Trips[Region],$A30)` does. With it, the option that each category is.
fn chart_filter(
    session: &Session,
    spec: &Chart,
    filters: &[Held],
) -> Option<(String, Vec<Option<String>>)> {
    let names = chart::cells(session, spec.categories.as_ref()?).ok()?;
    let first = names.range.start.to_string().to_lowercase();
    let formula = |text: &String| {
        let at = chart::cells(session, text).ok()?;
        match &session.cells(&at.sheet).get(&at.range.start)?.content {
            Content::Formula(formula) => Some(squeezed(formula)),
            _ => None,
        }
    };
    let formulas: Vec<String> = spec.series.iter().filter_map(|s| formula(&s.values)).collect();
    let looks_up = |(table, column): &(String, String)| {
        let column = squeezed(&format!("{table}[{column}]"));
        let part_of_a_name = |c: char| c.is_alphanumeric() || matches!(c, '_' | '.' | '\\' | '?');
        let places = formulas.iter().flat_map(|f| f.match_indices(&column).map(move |m| (f, m)));
        places.filter(|(f, (at, _))| !f[..*at].ends_with(part_of_a_name)).any(|(f, (at, found))| {
            let after =
                f[at + found.len()..].strip_prefix([',', '=']).and_then(|a| a.strip_prefix(&first));
            after.is_some_and(|a| !a.starts_with(|c: char| c.is_alphanumeric() || c == ':'))
        })
    };
    // A chart's file has the addresses, however the column was written when it was made.
    let own = |(table, column): &(String, String)| {
        let tables = session.tables();
        let table = tables.iter().find(|(_, t)| t.name.to_lowercase() == *table);
        table.is_some_and(|(_, t)| {
            let at = t.columns.iter().position(|c| c.to_lowercase() == *column);
            let col = at.and_then(|at| Some(t.at.range.start.col + u32::try_from(at).ok()?));
            let (rows, cells) = (t.at.range, names.range);
            t.at.sheet == names.sheet
                && col == Some(cells.start.col)
                && col == Some(cells.end.col)
                && (rows.start.row..=rows.end.row).contains(&cells.start.row)
                && cells.end.row <= rows.end.row
        })
    };
    let about = |f: &&Held| {
        f.view.control == Control::Choice && f.columns.iter().any(|c| own(c) || looks_up(c))
    };
    let mut found = filters.iter().filter(about);
    let one = found.next()?;
    if found.next().is_some() {
        return None;
    }
    let pick = |pos| one.texts.get(&key(&session.value(&names.sheet, pos))).cloned();
    // One for each name that the chart draws.
    let (_, all) = chart::drawn(session, spec).categories?.ok()?;
    let picks = all.into_iter().map(pick).collect();
    Some((one.view.cell.clone(), picks))
}

/// A formula without what does not change its meaning, to look for a part of it.
fn squeezed(formula: &str) -> String {
    formula.replace(['$', ' '], "").to_lowercase()
}

/// The rows of a table tile, filtered and in order.
pub(crate) struct Rows {
    pub at: Target,
    pub columns: Vec<(u32, ColumnView)>,
    pub rows: Vec<u32>,
    sort: Option<Order>,
    /// Whether there are rows at all, before the filters.
    any: bool,
    /// Why the rows are not in the order that the file asks for.
    problem: Option<String>,
    waiting: bool,
}

impl Rows {
    fn view(mut self, session: &Session, most: usize, filters: &[Held]) -> TableView {
        for (col, column) in &mut self.columns {
            let filter = filters.iter().find(|f| Some(&f.view.cell) == column.filter.as_ref());
            let Some(filter) = filter else { continue };
            let pick = |row: &u32| {
                let value = session.value(&self.at.sheet, CellPos::new(*row, *col));
                filter.texts.get(&key(&value)).cloned()
            };
            column.picks = self.rows.iter().take(most).map(pick).collect();
        }
        let mut colors = BTreeMap::new();
        let area = self.at.range;
        // Read in one go, so that a scale that rows share is worked out once.
        let mut sparks = session.sparks(&self.at.sheet, area);
        if !sparks.is_empty() {
            let kit = session.kit();
            let named = |name: &str| (Color::token(name), name.to_string());
            let own = sparks.values().flat_map(|s| {
                let all = s.marks.iter().map(|(_, color)| color).chain([&s.color]);
                all.map(|color| (color.clone(), color.to_string()))
            });
            for (color, name) in own.chain([named("border-strong")]) {
                let in_theme = |theme| kit.color(theme, &color);
                if let (Some(light), Some(dark)) = (in_theme(Theme::Light), in_theme(Theme::Dark)) {
                    colors.insert(name, format!("light-dark({light}, {dark})"));
                }
            }
            for (col, column) in &mut self.columns {
                let rows = self.rows.iter().take(most);
                let found: Vec<_> =
                    rows.map(|row| sparks.remove(&CellPos::new(*row, *col))).collect();
                if found.iter().any(Option::is_some) {
                    column.sparks = found;
                }
            }
        }
        let text = |row: u32, col: u32| session.shown(&self.at.sheet, CellPos::new(row, col)).text;
        let line = |row: &u32| self.columns.iter().map(|(col, _)| text(*row, *col)).collect();
        TableView {
            rows: self.rows.iter().take(most).map(line).collect(),
            total: self.rows.len(),
            sort: self.sort,
            colors,
            columns: self.columns.into_iter().map(|(_, column)| column).collect(),
        }
    }
}

fn rows_of(
    session: &Session,
    source: &str,
    wanted: &[String],
    sort: Option<&Sort>,
    asked: Option<&Order>,
    filters: &[Held],
) -> Result<Rows, Refused> {
    let at = target::resolve(session, source)?;
    let table = session.named_tables().into_iter().find(|t| t.at == at);
    let (sheet, whole) = (&at.sheet, at.range);
    let used = session.used(sheet).map_or(whole.start, |used| used.end);
    let right = whole.end.col.min(used.col.max(whole.start.col));
    let mut names: Vec<String> = match &table {
        Some(table) => table.columns.clone(),
        None => (whole.start.col..=right)
            .map(|col| session.shown(sheet, CellPos::new(whole.start.row, col)).text)
            .collect(),
    };
    names.truncate((right - whole.start.col + 1) as usize);
    let find = |name: &str| {
        let lower = name.trim().to_lowercase();
        let at = names.iter().position(|n| n.trim().to_lowercase() == lower);
        at.map(|at| whole.start.col + at as u32)
            .ok_or_else(|| Refused(format!("`{source}` has no column `{name}`.")))
    };
    let first = whole.start.row + 1;
    let end = whole.end.row.min(used.row.max(whole.start.row));
    let end = end - u32::from(table.as_ref().is_some_and(|t| t.totals) && end == whole.end.row);
    // Below a plain range, other columns of the sheet may go on.
    let value = |row: u32, col: u32| session.value(sheet, CellPos::new(row, col));
    let blank = |row: u32| (whole.start.col..=right).all(|c| value(row, c) == CellValue::Blank);
    let last = match table {
        Some(_) => end,
        None => (first..=end).rev().find(|row| !blank(*row)).unwrap_or(whole.start.row),
    };

    // Only a table's columns have names that a filter can mean.
    let name = table.as_ref().map(|t| t.name.to_lowercase());
    let mut rules: Vec<(u32, &Held)> = Vec::new();
    for filter in filters {
        for (of, column) in &filter.columns {
            if Some(of) == name.as_ref() {
                // The filter itself says when its column is gone.
                rules.extend(find(column).ok().map(|col| (col, filter)));
            }
        }
    }
    let mut rows: Vec<u32> = (first..=last)
        .filter(|&row| rules.iter().all(|(col, f)| f.rule.passes(&value(row, *col))))
        .collect();
    // A person's order goes with its column, and the file's order stands again.
    let asked = asked.cloned().filter(|sort| find(&sort.column).is_ok());
    let sort = asked
        .or(sort.map(|s| Order { column: s.column.clone(), descending: s.descending }))
        .map(|sort| find(&sort.column).map(|col| (sort, col)));
    let (sort, problem) = match sort.transpose() {
        Ok(sort) => (sort, None),
        Err(why) => (None, Some(why.0)),
    };
    let sort = match sort {
        Some((sort, col)) => {
            let mut keyed: Vec<(CellValue, u32)> =
                rows.iter().map(|&row| (value(row, col), row)).collect();
            keyed.sort_by(|(a, _), (b, _)| {
                // What has no value stays at the end either way.
                let none = |v: &CellValue| matches!(v, CellValue::Blank | CellValue::Error { .. });
                match (none(a), none(b)) {
                    (false, false) if sort.descending => compare(b, a),
                    (false, false) => compare(a, b),
                    (a, b) => a.cmp(&b),
                }
            });
            rows = keyed.into_iter().map(|(_, row)| row).collect();
            Some(sort)
        }
        None => None,
    };
    let shows: Vec<u32> = match wanted {
        [] => (whole.start.col..=right).collect(),
        wanted => wanted.iter().map(|name| find(name)).collect::<Result<_, _>>()?,
    };
    let sample: Vec<u32> = (first..=last).take(50).collect();
    let dated = |row: u32, col: u32| {
        let code = chart::code_at(session, sheet, CellPos::new(row, col));
        code.and_then(|code| NumberFormat::parse(&code).ok()).is_some_and(|f| f.is_date())
    };
    let columns = shows.iter().map(|&col| {
        let kinds: Vec<CellValue> = sample.iter().map(|&row| value(row, col)).collect();
        let number = |v: &CellValue| matches!(v, CellValue::Number(_));
        let choice = |(at, f): &&(u32, &Held)| *at == col && f.view.control == Control::Choice;
        let view = ColumnView {
            name: names.get((col - whole.start.col) as usize).cloned().unwrap_or_default(),
            number: kinds.iter().any(number)
                && !sample.iter().any(|&row| dated(row, col))
                && !kinds.iter().any(|v| matches!(v, CellValue::Text(_))),
            filter: rules.iter().find(choice).map(|(_, f)| f.view.cell.clone()),
            picks: Vec::new(),
            sparks: Vec::new(),
        };
        (col, view)
    });
    let columns: Vec<_> = columns.collect();
    let waiting = sample.iter().any(|&row| shows.iter().any(|&col| waits(&value(row, col))));
    Ok(Rows { columns, rows, sort, any: first <= last, problem, waiting, at })
}

/// Excel's order: numbers, then text without regard to case, then false and true.
fn compare(a: &CellValue, b: &CellValue) -> Ordering {
    let rank = |v: &CellValue| match v {
        CellValue::Number(_) => 0,
        CellValue::Text(_) => 1,
        CellValue::Bool(_) => 2,
        CellValue::Error { .. } => 3,
        CellValue::Blank => 4,
    };
    match (a, b) {
        (CellValue::Number(a), CellValue::Number(b)) => a.total_cmp(b),
        (CellValue::Text(a), CellValue::Text(b)) => a.to_lowercase().cmp(&b.to_lowercase()),
        (CellValue::Bool(a), CellValue::Bool(b)) => a.cmp(b),
        _ => rank(a).cmp(&rank(b)),
    }
}

/// Every row that a table tile has now, filtered and in order.
pub(crate) fn table_rows(
    session: &Session,
    file: &Dashboard,
    tile: &Tile,
    asked: &Asked,
) -> Result<Rows, Refused> {
    let TileKind::Table { source, columns, sort, .. } = &tile.kind else {
        return Err(Refused("This tile is not a table.".into()));
    };
    let filters = held(session, file);
    rows_of(session, source, columns, sort.as_ref(), asked.sorts.get(&tile.id), &filters)
}

/// The values behind a tile as CSV, whole numbers and ISO dates and not as formatted. For a table that
/// is every row that matches the filters.
pub fn csv(session: &Session, id: &str, tile: &str, asked: &Asked) -> Result<String, Refused> {
    let file = file(session, id)?;
    let tile = file.tiles.iter().filter_map(Item::known).find(|t| t.id == tile);
    let tile = tile.ok_or_else(|| Refused("There is no such tile.".into()))?;
    let at = |sheet: &str, pos: CellPos| {
        let format = chart::code_at(session, sheet, pos);
        plain(&session.value(sheet, pos), format.as_deref())
    };
    let title = |or: &str| tile.title.as_ref().map_or(or.into(), |t| said(session, t).text);
    let mut lines: Vec<Vec<String>> = Vec::new();
    match &tile.kind {
        TileKind::Table { .. } => {
            let found = table_rows(session, &file, tile, asked)?;
            lines.push(found.columns.iter().map(|(_, c)| c.name.clone()).collect());
            for row in &found.rows {
                let cell =
                    |(col, _): &(u32, ColumnView)| at(&found.at.sheet, CellPos::new(*row, *col));
                lines.push(found.columns.iter().map(cell).collect());
            }
        }
        TileKind::Chart { chart } => {
            let (data, problems) = chart::data(session, &chart::spec(session, chart)?);
            if let Some(why) = problems.into_iter().next() {
                return Err(Refused(why));
            }
            lines = chart_rows(&data);
        }
        TileKind::Kpi { value, .. } => {
            let cell = target::resolve(session, value)?;
            lines.push(vec![title("Value")]);
            lines.push(vec![at(&cell.sheet, cell.range.start)]);
        }
        TileKind::Note { .. } => return Err(Refused("A note has no values.".into())),
    }
    let line = |cells: &Vec<String>| cells.iter().map(|c| quoted(c)).collect::<Vec<_>>().join(",");
    Ok(lines.iter().map(|cells| line(cells) + "\r\n").collect())
}

fn chart_rows(data: &ChartData) -> Vec<Vec<String>> {
    let across = data.series.iter().any(|s| !s.x.is_empty());
    let name = |at: usize| match data.series[at].name.as_str() {
        "" => format!("Series {}", at + 1),
        name => name.to_string(),
    };
    let mut lines = Vec::new();
    if across {
        lines.push(["Series", "Across", "Up"].map(String::from).to_vec());
        for (at, series) in data.series.iter().enumerate() {
            for (x, y) in series.x.iter().zip(&series.values) {
                let x = plain(x, series.x_format.as_deref());
                lines.push(vec![name(at), x, plain(y, series.format.as_deref())]);
            }
        }
        return lines;
    }
    let all = 0..data.series.len();
    lines.push([String::new()].into_iter().chain(all.map(name)).collect());
    let most = data.series.iter().map(|s| s.values.len()).max().unwrap_or(0);
    for at in 0..most {
        let category = data.categories.get(at).map_or(String::new(), |category| {
            let day = category.number.filter(|_| category.date).and_then(Date::from_serial);
            day.map_or(category.text.clone(), |day| day.to_string())
        });
        let value = |s: &sheet_chart::SeriesData| {
            s.values.get(at).map_or(String::new(), |v| plain(v, s.format.as_deref()))
        };
        lines.push([category].into_iter().chain(data.series.iter().map(value)).collect());
    }
    lines
}

fn plain(value: &CellValue, format: Option<&str>) -> String {
    let date = || format.and_then(|f| NumberFormat::parse(f).ok()).is_some_and(|f| f.is_date());
    match value {
        CellValue::Blank => String::new(),
        CellValue::Text(text) => text.clone(),
        CellValue::Number(n) if date() => {
            Date::from_serial(*n).map_or_else(|| crate::read::plain(value), |date| date.to_string())
        }
        value => crate::read::plain(value),
    }
}

fn quoted(cell: &str) -> String {
    // A spreadsheet program would run a text that starts like this as a formula.
    let runs = cell.starts_with(['=', '+', '-', '@', '\t', '\r']) && cell.parse::<f64>().is_err();
    let cell = &if runs { format!("'{cell}") } else { cell.to_string() };
    match cell.contains([',', '"', '\n', '\r']) {
        true => format!("\"{}\"", cell.replace('"', "\"\"")),
        false => cell.to_string(),
    }
}
