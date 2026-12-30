//! What Claude's tools for charts and dashboards do. Every range a call names is found first and
//! written into the file with its sheet, so that a chart never waits for a cell that is not there.

use std::cell::RefCell;
use std::collections::HashSet;

use serde::Deserialize;
use serde_json::{Map as Json, Value, json};
use sheet_kit::Theme;
use sheet_model::book::is_id;
use sheet_model::cells::{CellLine, Content};
use sheet_model::files::{
    Chart, ChartKind, Control, Dashboard, Filter, InputValue, Item, Knob, KnobKind, Options, Tile,
    TileKind,
};
use sheet_model::{CellRange, CellValue, Color, Role};
use yrs::TransactionMut;

use crate::board::{self, Asked, Board, Shows, Write};
use crate::build::{Done, given, read_args, refuse, run};
use crate::chart;
use crate::controls;
use crate::draw;
use crate::route::Call;
use crate::session::{Place, Refused, Session};
use crate::shape::as_written;
use crate::target::{self, Target};

/// How long the sides of a floating chart can be, in pixels.
pub(crate) const SIDES: std::ops::RangeInclusive<f64> = 80.0..=4000.0;
/// The size of a chart on a sheet that nobody sized, in CSS pixels.
const SIZE: (f64, f64) = (480.0, 300.0);
/// The rows a dashboard's table may show at once.
const MOST_ROWS: u64 = 1000;

type Object = Json<String, Value>;

/// Refuses a field that the tools do not know, which would be kept and never read.
fn only(fields: &Object, known: &[&str], what: &str) -> Result<(), Refused> {
    match fields.keys().find(|key| !known.contains(&key.as_str())) {
        Some(key) => {
            refuse(format!("{what} has no field `{key}`. Its fields are {}.", known.join(", ")))
        }
        None => Ok(()),
    }
}

fn object<'a>(value: &'a mut Value, what: &str) -> Result<&'a mut Object, Refused> {
    value.as_object_mut().ok_or_else(|| Refused(format!("{what} is an object.")))
}

/// Puts the fields that are given over those there are. null takes one away.
fn merge(into: &mut Object, given: Object) {
    for (key, value) in given {
        if value.is_null() {
            into.shift_remove(&key);
        } else {
            into.insert(key, value);
        }
    }
}

/// Finds the ranges that a call names, also on a sheet that the same call adds.
struct Finder<'a> {
    session: &'a Session,
    /// The dashboard's own sheet, which a cell without a sheet is on.
    home: Option<&'a str>,
    /// Whether that sheet is still to be added.
    new: bool,
}

impl Finder<'_> {
    fn range(&self, text: &str) -> Result<String, Refused> {
        let text = text.trim();
        let (sheet, rest) = match target::split(text) {
            Some((sheet, rest)) => (sheet, rest),
            None => (None, text),
        };
        if let Some(home) = self.home {
            let own = sheet.as_ref().is_none_or(|s| s.to_lowercase() == home.to_lowercase());
            if own && let Some(range) = target::range(rest) {
                return Ok(format!("{}!{range}", target::quoted(home)));
            }
            if own && sheet.is_some() && self.new {
                return refuse(format!("`{text}` is not a range. Write it such as Plan!B4:D9."));
            }
        }
        let at = chart::cells(self.session, text)?;
        Ok(self.session.address(&at.sheet, at.range))
    }

    fn cell(&self, text: &str) -> Result<String, Refused> {
        let at = self.range(text)?;
        let range = target::split(&at).and_then(|(_, rest)| target::range(rest));
        match range.is_some_and(|range| range.start == range.end) {
            true => Ok(at),
            false => refuse(format!("`{text}` is several cells, and one is needed here.")),
        }
    }

    /// Finds cells that are read one after another, so they are one row or one column.
    fn line(&self, of: &mut Object, key: &str) -> Result<(), Refused> {
        let given = of.get(key).cloned();
        self.field(of, key, false)?;
        let at = of.get(key).and_then(Value::as_str).and_then(target::split);
        let block = at.and_then(|(_, rest)| target::range(rest));
        // One by its name is as wide as its cells are now.
        let named = of.get(key).and_then(Value::as_str).filter(|_| block.is_none());
        let named = named.and_then(|text| chart::cells(self.session, text).ok());
        let block = block.or(named.map(|at| at.range));
        if let Some(block) = block.filter(|at| at.rows() > 1 && at.cols() > 1) {
            let given = given.as_ref().and_then(Value::as_str).unwrap_or_default();
            return refuse(format!(
                "`{key}` is one row or one column, and `{given}` is {} rows of {}. Give each its own.",
                block.rows(),
                block.cols()
            ));
        }
        Ok(())
    }

    /// Finds the range in a field, when the field is there.
    fn field(&self, of: &mut Object, key: &str, one: bool) -> Result<(), Refused> {
        let Some(value) = of.get_mut(key).filter(|value| !value.is_null()) else { return Ok(()) };
        let Some(text) = value.as_str() else {
            return refuse(format!("`{key}` is a range as text, such as \"Plan!B4:B9\"."));
        };
        *value = match one {
            true => self.cell(text)?,
            false => match chart::by_name(self.session, text)? {
                Some(name) => name,
                None => self.range(text)?,
            },
        }
        .into();
        Ok(())
    }

    /// Words are text, or the cell that holds them.
    fn words(&self, of: &mut Object, key: &str) -> Result<(), Refused> {
        match of.get_mut(key) {
            Some(Value::Object(cell)) => {
                only(cell, &["ref"], &format!("`{key}`"))?;
                if !cell.contains_key("ref") {
                    return refuse(format!("`{key}` needs its cell in `ref`."));
                }
                self.field(cell, "ref", true)
            }
            None | Some(Value::Null | Value::String(_)) => Ok(()),
            Some(_) => refuse(format!("`{key}` is text, or {{\"ref\": \"Plan!B4\"}} for a cell.")),
        }
    }

    fn format(&self, of: &Object) -> Result<(), Refused> {
        let name = of.get("format").and_then(Value::as_str);
        match name.filter(|name| !self.session.has_format(name)) {
            Some(name) => {
                let all: Vec<&str> = self.session.format_names().collect();
                refuse(format!(
                    "There is no number format `{name}`. Use one of {}, or name a new one with \
                     set_style's `formats`.",
                    all.join(", ")
                ))
            }
            None => Ok(()),
        }
    }
}

/// An id that is given, if a file can have it.
fn check_id(id: &str) -> Result<(), Refused> {
    if sheet_model::book::kept_by_windows(id) {
        return refuse(format!(
            "`{id}` cannot be an id, since Windows keeps that name for itself."
        ));
    }
    match is_id(id) && !id.starts_with(|c: char| c.is_ascii_digit()) {
        true => Ok(()),
        false => refuse(format!(
            "`{id}` cannot be an id. Use lowercase letters, digits and dashes, starting with a letter, \
             such as revenue-by-month."
        )),
    }
}

/// An id made from the first of some words that is there, and not taken yet.
fn make_id(words: &[Option<&str>], kind: &str, taken: impl Fn(&str) -> bool) -> String {
    let word = words.iter().flatten().find(|w| w.chars().any(|c| c.is_ascii_alphanumeric()));
    let word = word.copied().unwrap_or(kind);
    match word.trim_start().starts_with(|c: char| c.is_ascii_digit()) {
        true => target::new_id(&format!("{kind} {word}"), taken),
        false => target::new_id(word, taken),
    }
}

// ---- add_chart

const CHART: [&str; 12] = [
    "id",
    "remove",
    "type",
    "title",
    "subtitle",
    "place",
    "categories",
    "series",
    "axes",
    "legend",
    "source",
    "alt",
];
const SERIES: [&str; 11] = [
    "name",
    "values",
    "x",
    "as",
    "axis",
    "color",
    "labels",
    "highlight",
    "slices",
    "totals",
    "good",
];

fn chart_path(id: &str) -> String {
    format!("charts/{id}.json")
}

/// The tiles that show a chart, as `Dashboard: by-month`.
pub(crate) fn shown_by(session: &Session, chart: &str) -> Vec<String> {
    let mut out = Vec::new();
    for id in session.order().iter().filter(|id| board::has(session, id)) {
        let file = &session.files().parts[&format!("dashboards/{id}.json")];
        let tiles = file.get("tiles").and_then(Value::as_array).into_iter().flatten();
        for tile in tiles.filter(|t| t.get("chart").and_then(Value::as_str) == Some(chart)) {
            let tile = tile.get("id").and_then(Value::as_str).unwrap_or_default();
            out.push(format!("{}: {tile}", session.sheet_name(id)));
        }
    }
    out
}

fn is_waterfall(file: &Object) -> bool {
    file.get("type").and_then(Value::as_str) == Some("waterfall")
}

/// Finds the totals of a waterfall that names none, and writes its values beside its bars unless the call
/// says otherwise: a step that floats is hard to read from an axis.
fn complete_waterfall(session: &Session, file: &mut Object) -> Result<(), Refused> {
    let series = file.get_mut("series").and_then(Value::as_array_mut);
    let Some(series) = series else { return Ok(()) };
    let [one] = &mut series[..] else {
        return refuse(
            "A waterfall chart has one series, whose values are its totals and its steps.",
        );
    };
    let Some(one) = one.as_object_mut() else { return Ok(()) };
    one.entry("labels").or_insert(true.into());
    let Some(values) = one.get("values").and_then(Value::as_str) else { return Ok(()) };
    let at = chart::cells(session, values)?;
    match one.get("totals").and_then(Value::as_array) {
        None => {
            let totals = chart::find_totals(session, values)?;
            one.insert("totals".into(), totals.into());
        }
        Some(totals) => {
            for text in totals.iter().filter_map(Value::as_str) {
                let own = chart::cells(session, text)?;
                if own.sheet != at.sheet || !own.range.cells().all(|pos| at.range.contains(pos)) {
                    return refuse(format!("The total {text} is not one of the values, {values}."));
                }
            }
        }
    }
    Ok(())
}

/// The chart's file once a call's fields are in it.
fn chart_file(session: &Session, id: Option<&str>, mut args: Object) -> Result<Value, Refused> {
    let find = Finder { session, home: None, new: false };
    let old = id.and_then(|id| session.files().parts.get(&chart_path(id)));
    if let (Some(id), true) = (id, old.is_some()) {
        chart::spec(session, id)?;
    }
    let mut file = old.and_then(Value::as_object).cloned().unwrap_or_default();
    find.line(&mut args, "categories")?;
    if let Some(series) = args.get_mut("series").filter(|s| !s.is_null()) {
        let Some(list) = series.as_array_mut().filter(|list| !list.is_empty()) else {
            return refuse("`series` is a list with at least one series.");
        };
        for series in list {
            let series = object(series, "A series")?;
            only(series, &SERIES, "A series")?;
            series.retain(|_, value| !value.is_null());
            find.words(series, "name")?;
            find.line(series, "values")?;
            find.line(series, "x")?;
            if let Some(totals) = series.get_mut("totals") {
                let Some(totals) = totals.as_array_mut() else {
                    return refuse(
                        "`totals` is a list of cells, such as [\"Plan!B2\", \"Plan!B9\"].",
                    );
                };
                for total in totals {
                    let mut one = Object::from_iter([("totals".to_string(), total.take())]);
                    find.field(&mut one, "totals", false)?;
                    *total = one["totals"].take();
                }
            }
            let color = series.get("color").cloned();
            let slices = series.get("slices").and_then(Value::as_object);
            let all = color.iter().chain(slices.into_iter().flat_map(|slices| slices.values()));
            let all: Result<Vec<Color>, _> =
                all.map(|color| serde_json::from_value(color.clone())).collect();
            let all = all.map_err(|e| Refused(format!("A series' color does not read: {e}.")))?;
            let unknown = |color: &Color| {
                matches!(color, Color::Token(_))
                    && session.kit().color(Theme::Light, color).is_none()
            };
            if let Some(color) = all.into_iter().find(unknown) {
                return refuse(format!(
                    "The kit {} has no color `{color}`. Use one of its tokens, such as accent, or \
                     #rrggbb.",
                    session.kit().label
                ));
            }
        }
    }
    if let Some(axes) = args.get_mut("axes").filter(|a| !a.is_null()) {
        let axes = object(axes, "`axes`")?;
        only(axes, &["category", "value", "secondary"], "`axes`")?;
        let mut new = match file.get("axes") {
            Some(Value::Object(old)) => old.clone(),
            _ => Json::new(),
        };
        for (which, axis) in axes.iter_mut().filter(|(_, axis)| !axis.is_null()) {
            let axis = object(axis, "An axis")?;
            only(axis, &["title", "format", "min", "max", "hidden"], "An axis")?;
            find.format(axis)?;
            let mut whole = match new.get(which) {
                Some(Value::Object(old)) => old.clone(),
                _ => Json::new(),
            };
            merge(&mut whole, std::mem::take(axis));
            *axis = whole;
        }
        merge(&mut new, std::mem::take(axes));
        *axes = new;
    }
    if let Some(place) = args.get_mut("place").filter(|p| !p.is_null()) {
        let place = object(place, "`place`")?;
        only(place, &["cell", "width", "height"], "`place`")?;
        let mut new = match file.get("place") {
            Some(Value::Object(old)) => old.clone(),
            _ => Json::new(),
        };
        if let Some(cell) = place.get("cell") {
            let text = cell.as_str().unwrap_or_default();
            let at = target::resolve(session, text)?;
            new.insert("sheet".into(), at.sheet.into());
            new.insert("cell".into(), at.range.start.to_string().into());
        } else if !new.contains_key("cell") {
            return refuse("`place` needs the `cell` for the chart's top left corner.");
        }
        for (key, size) in [("width", SIZE.0), ("height", SIZE.1)] {
            let given = place.get(key).filter(|v| !v.is_null());
            let had = new.get(key).cloned();
            let size = given.cloned().or(had).unwrap_or_else(|| json!(size));
            if !size.as_f64().is_some_and(|n| SIDES.contains(&n)) {
                return refuse(format!("`{key}` is in pixels, from 80 to 4000."));
            }
            new.insert(key.into(), size);
        }
        *place = new;
    }
    let was_waterfall = is_waterfall(&file);
    let is_new = args.get("series").is_some_and(Value::is_array);
    merge(&mut file, args);
    // The steps of a waterfall and the values of a column go up and down from different places.
    if !is_new && old.is_some() && is_waterfall(&file) != was_waterfall {
        let series = file.get_mut("series").and_then(Value::as_array_mut).into_iter().flatten();
        series.filter_map(Value::as_object_mut).for_each(|one| _ = one.shift_remove("good"));
    }
    if is_waterfall(&file) && (is_new || !was_waterfall) {
        complete_waterfall(session, &mut file)?;
    }
    file.insert("version".into(), 1.into());
    for (key, what) in [("type", "such as column, bar or line"), ("series", "a list of ranges")] {
        if !file.contains_key(key) {
            return refuse(format!("A new chart needs its `{key}`, {what}."));
        }
    }
    let chart: Chart = serde_json::from_value(Value::Object(file))
        .map_err(|e| Refused(format!("The chart does not read: {e}.")))?;
    if chart.kind == ChartKind::Scatter
        && let Some(at) = chart.series.iter().position(|s| s.x.is_none())
    {
        return refuse(format!("Series {} of a scatter chart needs its `x`.", at + 1));
    }
    serde_json::to_value(&chart).map_err(|e| Refused(format!("The chart cannot be saved: {e}.")))
}

/// A chart that is not there yet, as its id and its file.
pub(crate) fn new_chart(
    session: &Session,
    args: Value,
    taken: impl Fn(&str) -> bool,
) -> Result<(String, Value), Refused> {
    let Value::Object(args) = args else { return refuse("The arguments are an object.") };
    let file = chart_file(session, None, args)?;
    let title = file.get("title").and_then(Value::as_str);
    Ok((make_id(&[title], "chart", taken), file))
}

/// Adds a chart, changes the fields that are given, or removes one.
pub fn add_chart(
    session: &mut Session,
    txn: &mut TransactionMut,
    call: &Call,
    args: Value,
) -> Done {
    let Value::Object(mut args) = args else { return refuse("The arguments are an object.") };
    only(&args, &CHART, "add_chart")?;
    let remove = args.shift_remove("remove") == Some(Value::Bool(true));
    let given = match args.shift_remove("id") {
        None | Some(Value::Null) => None,
        Some(Value::String(id)) => Some(id),
        Some(_) => return refuse("`id` is text, such as revenue-by-month."),
    };
    let exists = |session: &Session, id: &str| session.files().parts.contains_key(&chart_path(id));
    let ready: RefCell<Option<(String, Option<Value>)>> = RefCell::default();
    let (mut out, after) = run(
        session,
        txn,
        call,
        |session| {
            let known = given.as_deref().is_some_and(|id| exists(session, id));
            if !known && (remove || given.is_some() && !args.contains_key("series")) {
                let ids = session.files().parts.keys();
                let ids = ids.filter_map(|p| p.strip_prefix("charts/")?.strip_suffix(".json"));
                let all: Vec<&str> = ids.collect();
                let has = match all.is_empty() {
                    true => "There are none yet".to_string(),
                    false => format!("The charts are {}", all.join(", ")),
                };
                let id = given.as_deref().unwrap_or_default();
                return refuse(format!("There is no chart `{id}`. {has}."));
            }
            let file = match remove {
                true => None,
                false => Some(chart_file(session, given.as_deref(), args)?),
            };
            let id = match &given {
                Some(id) => {
                    if !known {
                        check_id(id)?;
                    }
                    id.clone()
                }
                None => {
                    let title = file.as_ref().and_then(|f| f.get("title")).and_then(Value::as_str);
                    make_id(&[title], "chart", |id| exists(session, id))
                }
            };
            let places = vec![Place::Part(chart_path(&id))];
            ready.replace(Some((id, file)));
            Ok(places)
        },
        |draft| {
            let (id, file) = ready.borrow().clone().expect("the chart was made ready");
            match file {
                Some(Value::Object(file)) => *draft.part(&chart_path(&id)) = file,
                _ => draft.drop_part(&chart_path(&id)),
            }
            Ok(Vec::new())
        },
    )?;
    let session = after.as_ref().unwrap_or(session);
    let (id, _) = ready.into_inner().expect("the chart was made ready");
    let tiles = shown_by(session, &id);
    if remove {
        out["removed"] = id.into();
        if !tiles.is_empty() {
            out["stillOn"] = tiles.into();
        }
        return Ok(out);
    }
    let spec = chart::spec(session, &id)?;
    if let Some(place) = &spec.place {
        out["place"] = session.address(&place.sheet, CellRange::cell(place.cell)).into();
        let under = draw::under(session, place);
        // What a formula elsewhere fills has no content of its own.
        let filled = session.held(&place.sheet, under).into_iter().any(|(pos, line)| {
            line.content != Content::Blank || session.value(&place.sheet, pos) != CellValue::Blank
        });
        if filled {
            out["covers"] = format!(
                "The chart lies over cells that hold something, in {}. Move it with `place`.",
                session.address(&place.sheet, under)
            )
            .into();
        }
    } else if tiles.is_empty() {
        out["notShown"] =
            "No sheet and no dashboard shows this chart yet. Give it a `place`, or a tile with \
             add_dashboard."
                .into();
    }
    out["chart"] = id.into();
    if !tiles.is_empty() {
        out["tiles"] = tiles.into();
    }
    Ok(out)
}

// ---- add_dashboard

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AddDashboard {
    sheet: String,
    #[serde(default)]
    remove: bool,
    #[serde(default, deserialize_with = "given")]
    title: Option<Option<Value>>,
    #[serde(default, deserialize_with = "given")]
    subtitle: Option<Option<Value>>,
    #[serde(default, deserialize_with = "given")]
    takeaway: Option<Option<Value>>,
    #[serde(default)]
    filters: Option<Vec<Object>>,
    #[serde(default)]
    controls: Option<Vec<Object>>,
    #[serde(default)]
    tiles: Vec<Object>,
    #[serde(default)]
    remove_tiles: Vec<String>,
    #[serde(default)]
    order: Vec<String>,
}

const FILTER: [&str; 6] = ["cell", "to", "control", "label", "columns", "options"];

fn read_filter(find: &Finder, mut filter: Object) -> Result<Value, Refused> {
    only(&filter, &FILTER, "A filter")?;
    filter.retain(|_, value| !value.is_null());
    find.field(&mut filter, "cell", true)?;
    find.field(&mut filter, "to", true)?;
    find.field(&mut filter, "options", false)?;
    find.words(&mut filter, "label")?;
    let read: Filter = serde_json::from_value(Value::Object(filter))
        .map_err(|e| Refused(format!("A filter does not read: {e}.")))?;
    for column in &read.columns {
        if !column.trim().ends_with(']') {
            return refuse(format!(
                "`{column}` is not a table's column. Write it such as Trips[Region]."
            ));
        }
        let table = column.split_once('[').map_or("", |(table, _)| table).trim().to_lowercase();
        let tables = find.session.named_tables();
        let table = tables.iter().find(|t| t.name.to_lowercase() == table);
        // A table that is not there yet, or has no rows, is the dashboard's to report.
        if table.is_some_and(|table| table.at.range.rows() > 1 + u32::from(table.totals)) {
            chart::cells(find.session, column)?;
        }
    }
    match read.control {
        Control::Dates if read.to.is_none() => {
            return refuse("A filter for dates needs `to`, the cell for the last day.");
        }
        Control::Dates if read.to.as_ref() == Some(&read.cell) => {
            return refuse(
                "The first and the last day need a cell each: `to` is the same as `cell`.",
            );
        }
        Control::Choice if read.columns.is_empty() && read.options.is_none() => {
            return refuse("A choice needs its options: `columns`, or the cells in `options`.");
        }
        _ => {}
    }
    serde_json::to_value(&read).map_err(|e| Refused(format!("A filter cannot be saved: {e}.")))
}

const CONTROL: [&str; 8] = ["cell", "control", "label", "min", "max", "step", "options", "start"];

fn read_control(find: &Finder, mut control: Object) -> Result<Value, Refused> {
    only(&control, &CONTROL, "A control")?;
    control.retain(|_, value| !value.is_null());
    find.field(&mut control, "cell", true)?;
    if control.get("options").is_some_and(Value::is_string) {
        find.field(&mut control, "options", false)?;
    }
    find.words(&mut control, "label")?;
    let read: Knob = serde_json::from_value(Value::Object(control))
        .map_err(|e| Refused(format!("A control does not read: {e}.")))?;
    let Knob { cell, min, max, step, start, .. } = &read;
    let is_number = matches!(read.control, KnobKind::Slider | KnobKind::Number);
    let what = |why: &str| refuse(format!("The control of {cell} {why}"));
    if read.control == KnobKind::Slider && (min.is_none() || max.is_none()) {
        return what("is a slider, so it needs `min` and `max`.");
    }
    if !is_number && (min.is_some() || max.is_some() || step.is_some()) {
        return what("takes no numbers, so it has no `min`, `max` or `step`.");
    }
    if min.zip(*max).is_some_and(|(min, max)| min >= max) {
        return what("needs a `min` below its `max`.");
    }
    if step.is_some_and(|step| step <= 0.0 || min.zip(*max).is_some_and(|(a, b)| step > b - a)) {
        return what("needs a `step` above zero that fits between its `min` and `max`.");
    }
    match &read.options {
        None if read.control == KnobKind::Choice => {
            return what("is a choice, so it needs `options`: a list of values, or their cells.");
        }
        Some(_) if read.control != KnobKind::Choice => {
            return what("is no choice, so it has no `options`.");
        }
        Some(Options::Values(all)) if all.is_empty() => {
            return what("needs at least one of its `options`.");
        }
        _ => {}
    }
    let within = |n: f64| min.is_none_or(|min| n >= min) && max.is_none_or(|max| n <= max);
    let fits = match (start, read.control, &read.options) {
        (Some(InputValue::Number(n)), KnobKind::Slider | KnobKind::Number, _) => within(*n),
        // What the page keeps for a cell that holds a day.
        (Some(InputValue::Date { date, .. }), KnobKind::Slider | KnobKind::Number, _) => {
            within(date.serial())
        }
        (Some(InputValue::Bool(_)), KnobKind::Toggle, _) | (None, ..) => true,
        (Some(start), KnobKind::Choice, Some(Options::Values(all))) => all.contains(start),
        (Some(_), KnobKind::Choice, _) => true,
        _ => false,
    };
    if !fits {
        return what("cannot have that `start`: it is a value that the control can be set to.");
    }
    serde_json::to_value(&read).map_err(|e| Refused(format!("A control cannot be saved: {e}.")))
}

/// A control as a call has it. Without a `start` it keeps the one it had, which may be all that is left of
/// what its cell held before someone tried something else.
fn again(find: &Finder, control: &Object, was: &[Value]) -> Result<Value, Refused> {
    let read = read_control(find, control.clone())?;
    let place = |control: &Value| {
        let at = target::resolve(find.session, control["cell"].as_str()?).ok()?;
        Some(find.session.address(&at.sheet, at.range))
    };
    let here = place(&read);
    let old = was.iter().find(|old| here.is_some() && place(old) == here);
    let start = old.and_then(|old| old.get("start")).filter(|_| read.get("start").is_none());
    let Some(start) = start else { return Ok(read) };
    let mut kept = control.clone();
    kept.insert("start".into(), start.clone());
    // One that does not fit the new limits is of no use.
    read_control(find, kept).or(Ok(read))
}

/// Two that set one cell would each undo what the other did.
fn one_for_each(file: &Dashboard) -> Result<(), Refused> {
    let mut seen = HashSet::new();
    let filters = file.filters.iter().filter_map(Item::known);
    let filters = filters.flat_map(|filter| std::iter::once(&filter.cell).chain(&filter.to));
    let controls = file.controls.iter().filter_map(Item::known).map(|knob| &knob.cell);
    // Filters can share a cell, as they always could.
    let filters: HashSet<String> = filters.map(|cell| cell.to_lowercase()).collect();
    for cell in controls {
        if filters.contains(&cell.to_lowercase()) || !seen.insert(cell.to_lowercase()) {
            return refuse(format!("{cell} is set by two controls. Give each a cell of its own."));
        }
    }
    Ok(())
}

/// A tile with the fields of a call over the ones it had.
fn read_tile(find: &Finder, old: Option<&Value>, mut given: Object) -> Result<Value, Refused> {
    let mut tile = old.and_then(Value::as_object).cloned().unwrap_or_default();
    let kind = |tile: &Object| tile.get("type").and_then(Value::as_str).map(str::to_string);
    // What another kind of tile showed means nothing to this one.
    if let (Some(was), Some(is)) = (kind(&tile), kind(&given))
        && was != is
    {
        tile.retain(|key, _| ["id", "title", "width", "height"].contains(&key.as_str()));
    }
    let kind = kind(&given).or_else(|| kind(&tile));
    let fields: &[&str] = match kind.as_deref() {
        Some("kpi") => &["value", "format", "compare", "good", "trend"],
        Some("chart") => &["chart"],
        Some("table") => &["source", "columns", "sort", "rows"],
        Some("note") => &["text"],
        _ => return refuse("A tile needs its `type`: kpi, chart, table or note."),
    };
    let known: Vec<&str> = ["id", "type", "title", "width", "height"]
        .into_iter()
        .chain(fields.iter().copied())
        .collect();
    let id = given.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
    let what = match id.is_empty() {
        true => "A tile".to_string(),
        false => format!("The tile `{id}`"),
    };
    // Only what the call gives is checked and found. The rest stays as the file has it, also when a
    // newer version wrote it, or when it names cells that are gone.
    only(&given, &known, &what)?;
    let named = |why: Refused| Refused(format!("{what}: {why}"));
    for key in ["title", "text"] {
        find.words(&mut given, key).map_err(named)?;
    }
    find.field(&mut given, "value", true).map_err(named)?;
    find.line(&mut given, "trend").map_err(named)?;
    find.format(&given).map_err(named)?;
    if let Some(compare) = given.get_mut("compare").filter(|c| !c.is_null()) {
        let compare = object(compare, "`compare`").map_err(named)?;
        only(compare, &["to", "label", "show"], "`compare`").map_err(named)?;
        compare.retain(|_, value| !value.is_null());
        find.field(compare, "to", true).map_err(named)?;
        find.words(compare, "label").map_err(named)?;
    }
    if let Some(sort) = given.get_mut("sort").filter(|s| !s.is_null()) {
        only(object(sort, "`sort`").map_err(named)?, &["column", "descending"], "`sort`")
            .map_err(named)?;
    }
    if let Some(source) = given.get("source").and_then(Value::as_str).map(str::to_string) {
        let source = source.trim();
        if source.ends_with(']') {
            return refuse(format!(
                "{what}: `{source}` is a column. Give the table as `source`, and choose from it with \
                 `columns`."
            ));
        }
        let lower = source.to_lowercase();
        let tables = find.session.named_tables();
        let table = tables.into_iter().find(|table| table.name.to_lowercase() == lower);
        let source = match table {
            Some(table) => table.name,
            None => find.range(source).map_err(named)?,
        };
        given.insert("source".into(), source.into());
    }
    for (key, most) in [("width", 12), ("height", 12), ("rows", MOST_ROWS)] {
        if let Some(n) = given.get(key).filter(|n| !n.is_null())
            && !n.as_f64().is_some_and(|n| n.fract() == 0.0 && (1.0..=most as f64).contains(&n))
        {
            return refuse(format!("{what}: `{key}` is a whole number from 1 to {most}."));
        }
    }
    merge(&mut tile, given);
    let read: Tile = serde_json::from_value(Value::Object(tile))
        .map_err(|e| Refused(format!("{what} does not read: {e}.")))?;
    serde_json::to_value(&read).map_err(|e| Refused(format!("{what} cannot be saved: {e}.")))
}

fn id_of(tile: &Value) -> Option<&str> {
    tile.get("id").and_then(Value::as_str)
}

/// The tiles of a dashboard after a call: some gone, some changed, some added, and in a new order.
fn read_tiles(
    find: &Finder,
    mut all: Vec<Value>,
    asked: &AddDashboard,
) -> Result<Vec<Value>, Refused> {
    let place = |all: &[Value], id: &str| all.iter().position(|tile| id_of(tile) == Some(id));
    let missing = |all: &[Value], id: &str| {
        let ids: Vec<&str> = all.iter().filter_map(id_of).collect();
        Refused(format!("There is no tile `{id}`. The tiles are {}.", ids.join(", ")))
    };
    for id in &asked.remove_tiles {
        let at = place(&all, id).ok_or_else(|| missing(&all, id))?;
        all.remove(at);
    }
    for given in &asked.tiles {
        let mut given = given.clone();
        let id = given.get("id").and_then(Value::as_str).map(str::to_string);
        let at = id.as_deref().and_then(|id| place(&all, id));
        if at.is_none() {
            let id = match id {
                Some(id) => {
                    check_id(&id)?;
                    id
                }
                None => {
                    let word = |key: &str| given.get(key).and_then(Value::as_str);
                    let words = [word("title"), word("chart"), word("source")];
                    let kind = word("type").unwrap_or("tile");
                    make_id(&words, kind, |id| place(&all, id).is_some())
                }
            };
            given.insert("id".into(), id.into());
        }
        let tile = read_tile(find, at.map(|at| &all[at]), given)?;
        match at {
            Some(at) => all[at] = tile,
            None => all.push(tile),
        }
    }
    if !asked.order.is_empty() {
        // The tiles that are not named keep their order, after the others.
        let mut sorted = Vec::new();
        for id in &asked.order {
            let at = place(&all, id).ok_or_else(|| missing(&all, id))?;
            sorted.push(all.remove(at));
        }
        sorted.append(&mut all);
        all = sorted;
    }
    Ok(all)
}

/// Shows a sheet as a dashboard, or changes the dashboard it has.
pub fn add_dashboard(
    session: &mut Session,
    txn: &mut TransactionMut,
    call: &Call,
    args: Value,
) -> Done {
    let asked: AddDashboard = read_args(args)?;
    let name = asked.sheet.trim().to_string();
    let ready: RefCell<Option<(Option<String>, Object)>> = RefCell::default();
    let made: RefCell<String> = RefCell::default();
    let unset: RefCell<Vec<(Target, Content)>> = RefCell::default();
    let (mut out, after) = run(
        session,
        txn,
        call,
        |session| {
            let id = match target::sheet(session, &name) {
                // An id can be an old name, so it stands only for a dashboard that is there.
                Ok(id)
                    if session.sheet_name(&id).to_lowercase() == name.to_lowercase()
                        || board::has(session, &id) =>
                {
                    Some(id)
                }
                Ok(_) if asked.remove => {
                    return refuse(format!("The sheet `{name}` has no dashboard."));
                }
                Err(why) if asked.remove => return Err(why),
                _ => {
                    target::check_sheet_name(&name)?;
                    None
                }
            };
            let path = id.as_ref().map(|id| format!("dashboards/{id}.json"));
            let old = path.as_ref().and_then(|path| session.files().parts.get(path));
            let mut places: Vec<Place> = path.clone().map(Place::Part).into_iter().collect();
            if asked.remove {
                if old.is_none() {
                    return refuse(format!("The sheet `{name}` has no dashboard."));
                }
                ready.replace(Some((id, Json::new())));
                return Ok(places);
            }
            if let Some(old) = old
                && let Err(e) = serde_json::from_value::<Dashboard>(old.clone())
            {
                return refuse(format!("The dashboard of `{name}` cannot be read: {e}."));
            }
            let mut file = old.and_then(Value::as_object).cloned().unwrap_or_default();
            let home = id.as_deref().map_or(name.as_str(), |id| session.sheet_name(id));
            let find = Finder { session, home: Some(home), new: id.is_none() };
            let words = [
                ("title", &asked.title),
                ("subtitle", &asked.subtitle),
                ("takeaway", &asked.takeaway),
            ];
            for (key, words) in words {
                match words {
                    Some(Some(words)) => {
                        file.insert(key.into(), words.clone());
                        find.words(&mut file, key)?;
                    }
                    Some(None) => {
                        file.shift_remove(key);
                    }
                    None => {}
                }
            }
            if let Some(filters) = &asked.filters {
                let read = filters.iter().map(|filter| read_filter(&find, filter.clone()));
                let read: Vec<Value> = read.collect::<Result<_, _>>()?;
                file.insert("filters".into(), read.into());
            }
            if let Some(controls) = &asked.controls {
                let was =
                    file.get("controls").and_then(Value::as_array).cloned().unwrap_or_default();
                let read = controls.iter().map(|control| again(&find, control, &was));
                let read: Vec<Value> = read.collect::<Result<_, _>>()?;
                file.insert("controls".into(), read.into());
            }
            let tiles = match file.get("tiles") {
                Some(Value::Array(tiles)) => tiles.clone(),
                _ => Vec::new(),
            };
            file.insert("tiles".into(), read_tiles(&find, tiles, &asked)?.into());
            file.insert("version".into(), 1.into());
            let read: Dashboard = serde_json::from_value(Value::Object(file))
                .map_err(|e| Refused(format!("The dashboard does not read: {e}.")))?;
            if asked.filters.is_some() || asked.controls.is_some() {
                one_for_each(&read)?;
                let start = unset_cells(&find, &read);
                let cells = start.iter().filter(|(at, _)| !at.sheet.is_empty());
                places.extend(cells.map(|(at, _)| Place::Range(at.sheet.clone(), at.range)));
                unset.replace(start);
            }
            let Ok(Value::Object(file)) = serde_json::to_value(&read) else {
                return refuse("The dashboard cannot be saved.");
            };
            ready.replace(Some((id, file)));
            Ok(places)
        },
        |draft| {
            let (id, file) = ready.take().expect("the dashboard was made ready");
            let id = match id {
                Some(id) => id,
                None => draft.add_sheet(&name)?,
            };
            made.replace(id.clone());
            let path = format!("dashboards/{id}.json");
            if asked.remove {
                draft.drop_part(&path);
                return Ok(Vec::new());
            }
            *draft.part(&path) = file;
            let mut start = unset.take();
            for (at, _) in &mut start {
                if at.sheet.is_empty() {
                    at.sheet.clone_from(&id);
                }
            }
            let changed = start.iter().map(|(at, _)| at.clone()).collect();
            for (at, content) in start {
                let Some(sheet) = draft.sheet(&at.sheet) else { continue };
                let old = sheet.at(at.range.start);
                let mut line = old.unwrap_or_else(|| CellLine::new(Content::Blank));
                line.content = content;
                line.role.get_or_insert(Role::Input);
                sheet.put(at.range.start, Some(line));
            }
            Ok(changed)
        },
    )?;
    let session = after.as_ref().unwrap_or(session);
    let id = made.into_inner();
    if asked.remove {
        out["removed"] = session.sheet_name(&id).into();
        return Ok(out);
    }
    digest(session, &id, &mut out)?;
    Ok(out)
}

/// What to write in the cells of filters and controls that hold nothing yet, so that formulas find `All`,
/// `FALSE` or a control's start there and not a blank. A cell of a sheet that is still to be added has no sheet.
fn unset_cells(find: &Finder, file: &Dashboard) -> Vec<(Target, Content)> {
    let mut out = Vec::new();
    // Found by name alone, since an old sheet can have the new one's name as its id.
    let own = |text: &str| {
        let (sheet, rest) = target::split(text)?;
        let here = find.new && sheet.as_deref() == find.home;
        target::range(rest).filter(|_| here)
    };
    let filters = file.filters.iter().filter_map(Item::known).filter_map(|filter| {
        let start = match filter.control {
            Control::Choice => Content::Text(board::ALL.into()),
            Control::Toggle => Content::Bool(false),
            Control::Dates => return None,
        };
        Some((filter.cell.as_str(), start))
    });
    for (cell, start) in filters.chain(controls::starts(file)) {
        if let Some(range) = own(cell) {
            out.push((Target { sheet: String::new(), range }, start));
        } else if let Ok(at) = target::resolve(find.session, cell) {
            let line = find.session.cells(&at.sheet).get(&at.range.start);
            let filled = line.is_some_and(|line| line.content != Content::Blank);
            let value = find.session.value(&at.sheet, at.range.start);
            if !filled && value == CellValue::Blank {
                out.push((at, start));
            }
        }
    }
    out
}

/// Says again what a dashboard shows, in an answer that already does.
pub(crate) fn settle(session: &Session, out: &mut Value) {
    if out.get("dashboard").is_none() {
        return;
    }
    let Some(sheet) = out["sheet"].as_str() else { return };
    let Some(id) = session.order().iter().find(|id| session.sheet_name(id) == sheet) else {
        return;
    };
    // It was drawn a moment ago; if it cannot be now, that answer stands.
    let mut new = serde_json::json!({});
    if digest(session, id, &mut new).is_ok()
        && let (Value::Object(new), Some(out)) = (new, out.as_object_mut())
    {
        for key in ["takeaway", "filters", "controls", "presets", "tiles", "problems"] {
            out.shift_remove(key);
        }
        out.extend(new);
    }
}

/// What a dashboard shows, in a few words for each tile.
fn digest(session: &Session, id: &str, out: &mut Value) -> Result<(), Refused> {
    let Board { title, takeaway, filters, controls, presets, tiles, problems, .. } =
        board::board(session, id, &Asked::default())?;
    out["dashboard"] = title.into();
    out["sheet"] = session.sheet_name(id).into();
    if let Some(takeaway) = takeaway {
        out["takeaway"] = takeaway.problem.unwrap_or(takeaway.text).into();
    }
    let list = filters.into_iter().map(|filter| {
        let value = match filter.to {
            Some(to) => json!({ "from": filter.value, "to": to }),
            None => filter.value.into(),
        };
        let mut out = json!({ "filter": filter.label, "cell": filter.cell, "value": value });
        if let Some(problem) = filter.problem {
            out["problem"] = problem.into();
        }
        out
    });
    let list: Vec<Value> = list.collect();
    if !list.is_empty() {
        out["filters"] = list.into();
    }
    if !controls.is_empty() {
        let list = controls.into_iter().map(|control| {
            let mut out =
                json!({ "control": control.label, "cell": control.cell, "value": control.value });
            if let Some(start) = control.start.filter(|_| control.changed) {
                out["start"] = start.into();
            }
            if let Some(problem) = control.problem {
                out["problem"] = problem.into();
            }
            out
        });
        out["controls"] = list.collect();
    }
    if !presets.is_empty() {
        let list = presets.into_iter().map(|preset| match preset.problem {
            Some(why) => format!("{}: {why}", preset.name),
            None => preset.name,
        });
        out["presets"] = list.collect();
    }
    let list = tiles.into_iter().map(|tile| {
        let height = tile.height.map_or("auto".to_string(), |h| h.to_string());
        let shows = match tile.shows {
            Shows::Kpi { value, compare, .. } => {
                let compare = compare.map(|c| format!("{} {}", c.text, c.label));
                let parts: Vec<String> = value.into_iter().chain(compare).collect();
                parts.join(", ").trim().to_string()
            }
            Shows::Chart { chart, .. } => format!("chart {chart}"),
            Shows::Table(table) => format!("{} of {} rows", table.rows.len(), table.total),
            Shows::Note { text } => text.text.chars().take(80).collect(),
            Shows::Unknown => String::new(),
        };
        let mut out = json!({ "id": tile.id, "size": format!("{}x{height}", tile.width) });
        if !shows.is_empty() {
            out["shows"] = shows.into();
        }
        if let Some(problem) = tile.problem {
            out["problem"] = problem.into();
        }
        out
    });
    out["tiles"] = list.collect();
    if !problems.is_empty() {
        out["problems"] = problems.into();
    }
    Ok(())
}

/// The dashboards of a workbook for its overview: their sheets, filters and tiles.
pub(crate) fn list(session: &Session) -> Vec<Value> {
    let kind = |tile: &Item<Tile>| {
        let Some(tile) = tile.known() else { return "a tile that cannot be read".to_string() };
        let shows = match &tile.kind {
            TileKind::Kpi { value, .. } => format!("kpi {value}"),
            TileKind::Chart { chart } => format!("chart {chart}"),
            TileKind::Table { source, .. } => format!("table {source}"),
            TileKind::Note { .. } => "note".into(),
        };
        format!("{}: {shows}", tile.id)
    };
    let ids = session.order().iter().filter(|id| board::has(session, id));
    ids.map(|id| {
        let mut out = json!({ "sheet": session.sheet_name(id) });
        let file = session.files().parts[&format!("dashboards/{id}.json")].clone();
        match serde_json::from_value::<Dashboard>(file) {
            Ok(file) => {
                let cells = file.filters.iter().filter_map(Item::known).map(|f| f.cell.as_str());
                let cells: Vec<&str> = cells.collect();
                if !cells.is_empty() {
                    out["filters"] = cells.into();
                }
                let cells = file.controls.iter().filter_map(Item::known).map(|c| c.cell.as_str());
                let cells: Vec<&str> = cells.collect();
                if !cells.is_empty() {
                    out["controls"] = cells.into();
                }
                out["tiles"] = file.tiles.iter().map(kind).collect();
            }
            Err(e) => out["problem"] = format!("It cannot be read: {e}.").into(),
        }
        out
    })
    .collect()
}

// ---- set_filter

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SetFilter {
    #[serde(default)]
    sheet: Option<String>,
    values: Vec<Chosen>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Chosen {
    filter: String,
    value: Value,
}

/// Sets a dashboard's filters and controls, as a person does with its controls.
pub fn set_filter(
    session: &mut Session,
    txn: &mut TransactionMut,
    call: &Call,
    args: Value,
) -> Done {
    let SetFilter { sheet, values } = read_args(args)?;
    if values.is_empty() {
        return refuse("Give at least one filter and its value in `values`.");
    }
    let locale = as_written(call);
    let ready: RefCell<Vec<Write>> = RefCell::default();
    let on: RefCell<String> = RefCell::default();
    let (mut out, after) = run(
        session,
        txn,
        call,
        |session| {
            let id = match &sheet {
                Some(name) => target::sheet(session, name)?,
                None => {
                    let ids = session.order().iter().filter(|id| board::has(session, id));
                    match &ids.collect::<Vec<_>>()[..] {
                        [only] => (*only).clone(),
                        [] => return refuse("This workbook has no dashboard."),
                        all => {
                            let all: Vec<&str> =
                                all.iter().map(|id| session.sheet_name(id)).collect();
                            return refuse(format!(
                                "There are several dashboards: {}. Say which with `sheet`.",
                                all.join(", ")
                            ));
                        }
                    }
                }
            };
            let mut all: Vec<Write> = Vec::new();
            for Chosen { filter, value } in &values {
                all.extend(board::choose_typed(session, &id, filter, value, locale)?);
            }
            let places = all.iter().map(|write| match write {
                Write::Cell(at, _) => Place::Range(at.sheet.clone(), at.range),
                Write::Start { path, .. } => Place::Part(path.clone()),
            });
            let places = places.collect();
            ready.replace(all);
            on.replace(id);
            Ok(places)
        },
        |draft| {
            let chosen = ready.take();
            let changed = chosen.iter().filter_map(|write| match write {
                Write::Cell(at, _) => Some(at.clone()),
                Write::Start { .. } => None,
            });
            let changed = changed.collect();
            board::write(draft, chosen);
            Ok(changed)
        },
    )?;
    let session = after.as_ref().unwrap_or(session);
    digest(session, &on.into_inner(), &mut out)?;
    Ok(out)
}
