//! What a cell takes on from what is typed in it, as in Excel: a formula gets the number format of the
//! cells it reads, and a column that nobody sized makes room for a number that would not fit.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};

use serde_json::Value;
use sheet_model::address::col_number;
use sheet_model::cells::{CellLine, Cells, Content};
use sheet_model::{CellPos, CellValue};
use sheet_trace::parse::{Area, Expr, Kind, Op};

use crate::build::set_auto;
use crate::draw::COLUMN;
use crate::page::{Axis, bands, format_in, format_name, known_format};
use crate::session::{Draft, Refused, Session, lines};
use crate::{merges, wire};

/// Beyond this many cells at once, formulas take on no format: each has to look at what it reads.
pub(crate) const MOST_FORMULAS: usize = 1000;
/// How many numbers of a range are looked at for the format they share.
const MOST_READ: usize = 1000;
/// How many cells are gone through for one range, and for all formulas of one edit.
const MOST_PASSED: usize = 20_000;
const MOST_PASSED_IN_ALL: usize = 500_000;
/// How many typed numbers are looked at for the width they need.
const MOST_MEASURED: usize = 1000;

/// What a number format says of a number.
#[derive(Clone, Debug, PartialEq)]
enum Unit {
    Date,
    /// A time of day or a duration, with `places` 1 when it shows seconds.
    Time,
    /// By the sign of the currency, or what else amounts are in.
    Money(String),
    Percent,
    /// Any other: a count, or a number of decimals.
    Plain,
}

#[derive(Clone, Debug)]
struct Format {
    name: String,
    unit: Unit,
    places: usize,
}

/// A number whose sort cannot be told, such as one of two currencies.
struct Unknown;

/// What is known of a number: its format, or that it has none. `whole` says that it has no decimals.
#[derive(Default)]
struct Found {
    format: Option<Format>,
    whole: bool,
}

impl From<Format> for Found {
    fn from(format: Format) -> Self {
        Self { format: Some(format), whole: false }
    }
}

type Answer = Result<Found, Unknown>;

/// What the formulas of one edit looked up, so that a paste of many stays quick.
pub(crate) struct Looked {
    formats: RefCell<HashMap<String, Option<Format>>>,
    /// How many more cells may be gone through.
    left: Cell<usize>,
}

impl Default for Looked {
    fn default() -> Self {
        Self { formats: RefCell::default(), left: Cell::new(MOST_PASSED_IN_ALL) }
    }
}

/// The formula that `+5+3` or `-B2` stands for, which people begin with a sign on a number pad. A telephone
/// number, or words after a hyphen, are none. `typed` is what the cell would hold otherwise.
pub(crate) fn as_formula(session: &Session, typed: &Content) -> Option<String> {
    let Content::Text(text) = typed else { return None };
    let text = text.trim();
    if !text.starts_with(['+', '-']) || text.starts_with("--") {
        return None;
    }
    let formula = format!("={text}");
    let (mut reads, mut adds, mut known) = (false, false, true);
    sheet_trace::parse(&formula).ok()?.each(&mut |part| match &part.kind {
        Kind::Area(_) | Kind::Call { .. } | Kind::Table(_) => reads = true,
        Kind::Name { name, .. } => {
            known &= session.names().iter().any(|own| own.name.eq_ignore_ascii_case(name));
            reads = true;
        }
        // The parts of a telephone number, or two words.
        Kind::Binary(Op::Intersection, ..) => known = false,
        Kind::Binary(Op::Minus | Op::Divide, ..) if text.starts_with('+') => {}
        Kind::Binary(..) => adds = true,
        _ => {}
    });
    (known && (reads || adds)).then_some(formula)
}

/// Whether a cell's format is the one that its formula took on.
pub(crate) fn took_on(draft: &Draft, sheet: &str, line: &CellLine, looked: &Looked) -> bool {
    let (Some(format), Content::Formula(formula)) = (&line.format, &line.content) else {
        return false;
    };
    let none = Cells::new();
    format_of(&Reader { draft, sheet, new: &none, looked }, formula).as_ref() == Some(format)
}

/// Gives formulas without a format that of the cells they read, where the result is the same sort of
/// number. A total of dollar amounts is in dollars, and one amount over another is not. `open` has the
/// places of the formulas in `lines`, each with the format it keeps when nothing can be told.
pub(crate) fn take_on(
    draft: &mut Draft,
    sheet: &str,
    lines: &mut [(CellPos, CellLine)],
    open: Vec<(usize, Option<String>)>,
    looked: &Looked,
) {
    if open.is_empty() {
        return;
    }
    // Formulas that come with the cells they read go by those.
    let mut new: Cells = lines.iter().cloned().collect();
    for (at, before) in open {
        let (pos, line) = &mut lines[at];
        let Content::Formula(formula) = &line.content else { continue };
        let reader = Reader { draft, sheet, new: &new, looked };
        line.format = match sheet_trace::parse(formula).map(|expr| reader.of(&expr)) {
            Ok(Ok(Found { format: Some(Format { name, unit: Unit::Time, .. }), .. })) => {
                // A total of times may be the first one in the workbook.
                format_name(draft, &name).ok().or(before)
            }
            Ok(Ok(Found { format: Some(format), .. })) => Some(format.name),
            // The result is a count, a ratio or a number of days, and no amount or date any more. A
            // percentage may well be one still, and someone may have chosen how it shows.
            Ok(Ok(found)) => before.filter(|name| {
                let unit = reader.named(name).map(|format| format.unit);
                !found.whole && matches!(unit, Some(Unit::Percent | Unit::Plain))
            }),
            _ => before,
        };
        new.insert(*pos, line.clone());
    }
}

fn format_of(reader: &Reader, formula: &str) -> Option<String> {
    let found = reader.of(&sheet_trace::parse(formula).ok()?).ok()?;
    let name = found.format?.name;
    known_format(reader.draft, &name).or(Some(name))
}

struct Reader<'a> {
    draft: &'a Draft<'a>,
    sheet: &'a str,
    /// The cells of the sheet that are being typed.
    new: &'a Cells,
    looked: &'a Looked,
}

impl Reader<'_> {
    fn of(&self, expr: &Expr) -> Answer {
        match &expr.kind {
            Kind::Area(area) => self.read(area, None, false),
            Kind::Number(n) => Ok(Found { format: None, whole: n.fract() == 0.0 }),
            Kind::Percent(of) => match of.kind {
                Kind::Number(_) => Ok(Found::default()),
                _ => Err(Unknown),
            },
            Kind::Negative(of) | Kind::Positive(of) | Kind::Single(of) => self.of(of),
            Kind::Binary(op, a, b) if op.is_arithmetic() => {
                let (left, right) = (self.of(a)?, self.of(b)?);
                if matches!(op, Op::Times | Op::Divide)
                    && let Some(answer) = scaled(*op, (a, &left), (b, &right))
                {
                    return answer;
                }
                match op {
                    Op::Plus | Op::Minus => sum(*op, left, right),
                    Op::Times => product(left, right),
                    Op::Divide => quotient(left, right),
                    _ => Ok(Found::default()),
                }
            }
            Kind::Call { name, args } => self.call(name, args),
            _ => Err(Unknown),
        }
    }

    fn call(&self, name: &str, args: &[Expr]) -> Answer {
        let arg = |at: usize| args.get(at).map_or(Err(Unknown), |arg| self.of(arg));
        let all = |args: &[Expr]| {
            let mut found = args.iter().map(|arg| self.of(arg));
            let first = found.next().unwrap_or(Err(Unknown))?;
            found.try_fold(first, |all, next| either(all, next?))
        };
        let average = |found: Found| match found.format {
            // The average of whole numbers has decimals.
            Some(Format { unit: Unit::Plain | Unit::Percent, .. }) => Found::default(),
            _ => Found { whole: false, ..found },
        };
        match name {
            "SUM" => all(args).and_then(total),
            "SUMIFS" => arg(0).and_then(total),
            "SUMIF" => arg(if args.len() > 2 { 2 } else { 0 }).and_then(total),
            "MIN" | "MAX" => all(args),
            "AVERAGE" | "MEDIAN" => all(args).map(average),
            "AVERAGEIFS" => arg(0).map(average),
            "AVERAGEIF" => arg(if args.len() > 2 { 2 } else { 0 }).map(average),
            "ABS" | "ROUND" | "ROUNDUP" | "ROUNDDOWN" | "MROUND" | "LARGE" | "SMALL"
            | "IFERROR" | "IFNA" | "MINIFS" | "MAXIFS" => arg(0),
            "INDEX" | "XLOOKUP" => match args.get(if name == "INDEX" { 0 } else { 2 }) {
                Some(Expr { kind: Kind::Area(area), .. }) => {
                    let col = args.get(2).filter(|_| name == "INDEX").map(|col| &col.kind);
                    let col = match col {
                        Some(Kind::Number(n)) if *n >= 1.0 => Some(*n as u32 - 1),
                        _ => None,
                    };
                    self.read(area, col, true)
                }
                other => other.map_or(Err(Unknown), |arg| self.of(arg)),
            },
            "IF" => {
                // An empty text in place of a number says nothing.
                let is_number = |arg: &&Expr| !matches!(arg.kind, Kind::Text(_) | Kind::Missing);
                let ways: Vec<Expr> = args.iter().skip(1).filter(is_number).cloned().collect();
                all(&ways)
            }
            // A day that is worked out from another is written as that one.
            "EDATE" | "EOMONTH" | "WORKDAY" | "WORKDAY.INTL" => match arg(0) {
                Ok(Found { format: Some(day), .. }) if self.is_day(&day.name) => Ok(day.into()),
                _ => self.date(),
            },
            "TODAY" | "DATE" | "DATEVALUE" => self.date(),
            "TIME" | "TIMEVALUE" => {
                let has_seconds = !matches!(
                    args.get(2).map(|arg| &arg.kind),
                    None | Some(Kind::Missing) | Some(Kind::Number(0.0))
                );
                let name = if has_seconds { "h:mm:ss" } else { "h:mm" };
                Ok(Format { name: name.into(), unit: Unit::Time, places: has_seconds.into() }
                    .into())
            }
            "NOW" => self.named("datetime").map(Found::from).ok_or(Unknown),
            "COUNT" | "COUNTA" | "COUNTBLANK" | "COUNTIF" | "COUNTIFS" | "ROWS" | "COLUMNS"
            | "YEAR" | "MONTH" | "DAY" | "DAYS" | "NETWORKDAYS" | "LEN" => {
                Ok(Found { format: None, whole: true })
            }
            _ => Err(Unknown),
        }
    }

    fn date(&self) -> Answer {
        self.named("date").map(Found::from).ok_or(Unknown)
    }

    fn is_day(&self, name: &str) -> bool {
        format_in(self.draft, Some(&name.to_string())).is_some_and(|format| format.is_day())
    }

    /// The format that the numbers in some cells share, if most of them have one, or with `all` each of
    /// them. `col` looks only at one column of the area, counted from 0.
    fn read(&self, area: &Area, col: Option<u32>, all: bool) -> Answer {
        let session = self.draft.session();
        let sheet = match &area.sheets {
            None => self.sheet,
            Some(of) if of.external || of.last.is_some() => return Err(Unknown),
            Some(of) => {
                let name = of.first.to_lowercase();
                let is = |id: &&String| session.sheet_name(id).to_lowercase() == name;
                session.order().iter().find(is).ok_or(Unknown)?
            }
        };
        let mut range = area.range();
        if let Some(col) = col {
            let col = range.start.col.saturating_add(col);
            if col > range.end.col {
                return Err(Unknown);
            }
            (range.start.col, range.end.col) = (col, col);
        }
        // One cell that is empty or in error now has the format of what will be there.
        let one = range.start == range.end;
        let left = self.looked.left.get();
        if left == 0 {
            return Err(Unknown);
        }
        let mut passed = 0;
        let new = |pos: &CellPos| if sheet == self.sheet { self.new.get(pos) } else { None };
        let held = session.cells(sheet).range(range.start..=range.end);
        let held = held
            .take(left.min(MOST_PASSED))
            .inspect(|_| passed += 1)
            .filter(|(pos, _)| range.contains(**pos))
            .filter(|(pos, _)| new(pos).is_none())
            .map(|(pos, line)| (pos, line, session.value(sheet, *pos)));
        let own = self.new.range(range.start..=range.end).filter(|_| sheet == self.sheet);
        // What a new formula comes to is not known yet, but its format is.
        let own = own.filter_map(|(pos, line)| {
            let value = match &line.content {
                Content::Formula(_) | Content::Blank if line.format.is_some() => {
                    CellValue::Number(0.0)
                }
                content => wire::plain_value(content)?,
            };
            Some((pos, line, value))
        });
        let mut shared: Option<Format> = None;
        let (mut with, mut without, mut whole) = (0, 0, true);
        let numbers = own.chain(held).filter_map(|(pos, line, value)| match value {
            CellValue::Number(n)
                if range.contains(*pos) && (one || line.content != Content::Blank) =>
            {
                Some((line, n))
            }
            CellValue::Blank | CellValue::Error { .. } if one && line.format.is_some() => {
                Some((line, 0.0))
            }
            _ => None,
        });
        for (line, n) in numbers.take(MOST_READ) {
            let Some(format) = self.format(line) else {
                without += 1;
                whole &= n.fract() == 0.0;
                continue;
            };
            with += 1;
            shared = Some(match shared {
                None => format,
                Some(shared) => shared.with(format)?,
            });
        }
        self.looked.left.set(left - passed);
        match shared {
            // Nothing to go by: it may become an amount or a date.
            None if without == 0 => Err(Unknown),
            Some(_) if all && without > 0 => Err(Unknown),
            // Decimals that the format has no place for would not show.
            Some(Format { unit: Unit::Plain | Unit::Percent, .. }) if !whole => {
                Ok(Found::default())
            }
            Some(format) if with >= without => Ok(format.into()),
            Some(_) => Err(Unknown),
            None => Ok(Found { format: None, whole }),
        }
    }

    /// The format of a cell, unless it is `General` or text.
    fn format(&self, line: &CellLine) -> Option<Format> {
        match (&line.format, &line.content) {
            (Some(name), _) => self.named(name),
            (None, Content::Date(date)) if date.has_time() => self.named("datetime"),
            (None, Content::Date(_)) => self.named("date"),
            _ => None,
        }
    }

    fn named(&self, name: &str) -> Option<Format> {
        if let Some(known) = self.looked.formats.borrow().get(name) {
            return known.clone();
        }
        let format = self.look_up(name);
        self.looked.formats.borrow_mut().insert(name.to_string(), format.clone());
        format
    }

    fn look_up(&self, name: &str) -> Option<Format> {
        let format = format_in(self.draft, Some(&name.to_string()))?;
        if format.is_general() || format.is_text() {
            return None;
        }
        if format.is_time() {
            let places = usize::from(format.has_seconds());
            return Some(Format { name: name.to_string(), unit: Unit::Time, places });
        }
        let unit = if format.is_date() {
            Unit::Date
        } else if format.is_percent() {
            Unit::Percent
        } else {
            format.unit_words().map_or(Unit::Plain, Unit::Money)
        };
        Some(Format { name: name.to_string(), unit, places: format.places() })
    }
}

impl Format {
    /// One format for two numbers of the same sort: the one with more decimals.
    fn with(self, other: Self) -> Result<Self, Unknown> {
        if self.unit != other.unit {
            return Err(Unknown);
        }
        Ok(if other.places > self.places { other } else { self })
    }
}

/// Hours that go on past a day, which is what times add up to.
fn hours(seconds: bool) -> Found {
    let name = if seconds { "[h]:mm:ss" } else { "[h]:mm" };
    Format { name: name.into(), unit: Unit::Time, places: seconds.into() }.into()
}

/// What an amount of times comes to: a duration.
fn total(found: Found) -> Answer {
    match found.format {
        Some(Format { unit: Unit::Time, places, .. }) => Ok(hours(places > 0)),
        _ => no_date(found),
    }
}

fn no_date(found: Found) -> Answer {
    match &found.format {
        Some(Format { unit: Unit::Date | Unit::Time, .. }) => Err(Unknown),
        _ => Ok(found),
    }
}

/// One of two numbers, or both together.
fn either(a: Found, b: Found) -> Answer {
    let (format, other) = match (a.format, b.format) {
        (Some(a), Some(b)) => {
            return match (&a.unit, &b.unit) {
                // An amount and a count beside it.
                (Unit::Money(_), Unit::Plain) => Ok(a.into()),
                (Unit::Plain, Unit::Money(_)) => Ok(b.into()),
                _ => a.with(b).map(Found::from),
            };
        }
        (Some(format), None) => (format, b.whole),
        (None, Some(format)) => (format, a.whole),
        (None, None) => return Ok(Found { format: None, whole: a.whole && b.whole }),
    };
    // Decimals that the format has no place for would not show.
    let keeps = other || matches!(format.unit, Unit::Money(_) | Unit::Date | Unit::Time);
    Ok(if keeps { format.into() } else { Found::default() })
}

fn sum(op: Op, left: Found, right: Found) -> Answer {
    let time = |found: &Found| match found.format {
        Some(Format { unit: Unit::Time, places, .. }) => Some(places > 0),
        _ => None,
    };
    let is_date = |found: &Found| matches!(found.format, Some(Format { unit: Unit::Date, .. }));
    match (time(&left), time(&right)) {
        (Some(a), Some(b)) => return Ok(hours(a || b)),
        // A day with a time added to it is a moment, whose format the day may not have.
        (Some(_), None) if is_date(&right) => return Err(Unknown),
        (None, Some(_)) if is_date(&left) => return Err(Unknown),
        // Part of a day more or less, such as `A1+0.5`.
        (Some(_), None) if right.format.is_none() => return Ok(left),
        (None, Some(_)) if left.format.is_none() => return Ok(right),
        (None, None) => {}
        _ => return Err(Unknown),
    }
    match (is_date(&left), is_date(&right)) {
        // The days between two dates are a count.
        (true, true) if op == Op::Minus => Ok(Found::default()),
        (true, false) => Ok(left),
        (false, true) if op == Op::Plus => Ok(right),
        (false, false) => either(left, right),
        _ => Err(Unknown),
    }
}

/// What a time comes to that is multiplied or divided. None when neither is a time.
fn scaled(op: Op, (a, left): (&Expr, &Found), (b, right): (&Expr, &Found)) -> Option<Answer> {
    let time = |found: &Found| match &found.format {
        Some(Format { unit: Unit::Time, places, .. }) => Some(*places > 0),
        _ => None,
    };
    let by = |expr: &Expr| match expr.kind {
        Kind::Number(n) => Some(n),
        _ => None,
    };
    let (seconds, factor) = match (time(left), time(right)) {
        (None, None) => return None,
        // How many times one goes into the other.
        (Some(_), Some(_)) if op == Op::Divide => return Some(Ok(Found::default())),
        (Some(seconds), None) => (seconds, by(b)),
        (None, Some(seconds)) if op == Op::Times => (seconds, by(a)),
        _ => return Some(Err(Unknown)),
    };
    Some(match factor {
        // The hours, minutes or seconds in it are a number.
        Some(n) if op == Op::Times && [24.0, 1440.0, 86_400.0].contains(&n) => Ok(Found::default()),
        Some(_) => Ok(hours(seconds)),
        None => Err(Unknown),
    })
}

fn product(left: Found, right: Found) -> Answer {
    let whole = left.whole && right.whole;
    let (left, right) = (no_date(left)?.format, no_date(right)?.format);
    match (left, right) {
        (Some(Format { unit: Unit::Money(_), .. }), Some(Format { unit: Unit::Money(_), .. })) => {
            Err(Unknown)
        }
        (Some(money @ Format { unit: Unit::Money(_), .. }), _)
        | (_, Some(money @ Format { unit: Unit::Money(_), .. })) => Ok(money.into()),
        _ => Ok(Found { format: None, whole }),
    }
}

fn quotient(left: Found, right: Found) -> Answer {
    match (no_date(left)?.format, no_date(right)?.format.map(|format| format.unit)) {
        // One amount over another is a ratio.
        (_, Some(Unit::Money(_))) => Ok(Found::default()),
        // An amount for each of something is an amount.
        (Some(money @ Format { unit: Unit::Money(_), .. }), _) => Ok(money.into()),
        _ => Ok(Found::default()),
    }
}

/// How wide a column has to be for each typed amount, date or whole number, and for each formula with a
/// format once `value` knows what it comes to. A plain number with decimals is left out, as it is
/// rounded to fit.
pub(crate) fn widths(
    draft: &Draft,
    lines: &[(CellPos, CellLine)],
    value: impl Fn(CellPos) -> CellValue,
) -> Vec<(CellPos, f64)> {
    let needs = lines.iter().take(MOST_MEASURED).filter_map(|(pos, line)| {
        let value = match &line.content {
            Content::Formula(_) => line.format.as_ref().map(|_| value(*pos))?,
            content => wire::plain_value(content)?,
        };
        let CellValue::Number(_) = value else { return None };
        let name = match (&line.format, &line.content) {
            (Some(name), _) => name.clone(),
            (None, Content::Date(date)) if date.has_time() => "datetime".into(),
            (None, Content::Date(_)) => "date".into(),
            _ => "general".into(),
        };
        let format = format_in(draft, Some(&name))?;
        let text = format.show(&value).text;
        if format.is_general() && text.contains(['.', 'E']) {
            return None;
        }
        let session = draft.session();
        let look = session.look(line, &CellValue::Blank);
        let usual = session.kit().font.size;
        let scale = look.size.unwrap_or(usual) / usual;
        let scale = if look.bold == Some(true) { scale * 1.08 } else { scale };
        let indent = f64::from(look.indent.unwrap_or(0)) * 9.0;
        Some((*pos, (length(&text) * scale + indent + 16.0).ceil()))
    });
    needs.collect()
}

/// About how long a number is in the grid's font, and rather too long than too short, as nothing here
/// can measure it.
fn length(text: &str) -> f64 {
    let narrow = |c: char| matches!(c, ',' | '.' | ':' | ' ' | '-' | '/' | '(' | ')');
    text.chars().map(|c| if narrow(c) { 5.5 } else { 8.5 }).sum()
}

/// Makes columns as wide as the numbers typed in them need, where nobody has sized or hidden them.
pub(crate) fn make_room(
    draft: &mut Draft,
    id: &str,
    needs: &[(CellPos, f64)],
) -> Result<(), Refused> {
    if needs.iter().all(|(_, need)| *need <= COLUMN) {
        return Ok(());
    }
    let merged = merges::on(draft, id);
    let mut wide: BTreeMap<u32, f64> = BTreeMap::new();
    for (pos, need) in needs {
        // A merged cell has the room of its other columns too.
        if *need > COLUMN && !merged.iter().any(|range| range.contains(*pos)) {
            let most = wide.entry(pos.col).or_insert(*need);
            *most = most.max(*need);
        }
    }
    let part = draft.part(&format!("sheets/{id}.json"));
    let list = part.get("columns").and_then(Value::as_array).cloned().unwrap_or_default();
    let is = |band: &Value, key: &str| band.get(key) == Some(&Value::Bool(true));
    let may_grow = |col: u32, need: f64| {
        let covers = |band: &&Value| {
            lines(band, &col_number).is_some_and(|l| (l.first..=l.last).contains(&col))
        };
        list.iter().find(covers).is_none_or(|band| {
            let size = band.get("size").and_then(Value::as_f64);
            !is(band, "hidden") && size.is_none_or(|size| is(band, "auto") && size < need)
        })
    };
    for (col, need) in wide {
        if may_grow(col, need) {
            bands(draft, id, Axis::Col, |list, _, read, write| {
                set_auto(list, col, need, read, write);
            })?;
        }
    }
    Ok(())
}
