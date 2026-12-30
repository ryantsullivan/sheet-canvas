//! The JSON files of a workbook as types, one for each schema in `schemas/`. Ranges stay as text,
//! so a file keeps them as they were written; [`crate::reference::SheetRange`] reads them.
//!
//! Every type keeps the fields it does not know in `other`, and writes them back.

use std::collections::BTreeMap;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};

use crate::address::CellPos;
use crate::calc::Lines;
use crate::style::{CellStyle, Color, Hue};
use crate::value::finite_or_error;
use crate::{CellRange, ErrorCode, MAX_ROWS};

type Other = Map<String, Value>;

/// The version every file but a published range carries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct V1;

impl Serialize for V1 {
    fn serialize<S: Serializer>(&self, out: S) -> Result<S::Ok, S::Error> {
        out.serialize_u32(1)
    }
}

impl<'de> Deserialize<'de> for V1 {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        match whole(from)? {
            1 => Ok(Self),
            n => Err(serde::de::Error::custom(format!("version {n} is newer than this one reads"))),
        }
    }
}

/// A whole number, also when it is written as `1.0`.
#[derive(Deserialize)]
#[serde(try_from = "f64")]
struct Whole(u32);

impl TryFrom<f64> for Whole {
    type Error = String;

    fn try_from(n: f64) -> Result<Self, String> {
        let whole = n.fract() == 0.0 && (0.0..=f64::from(u32::MAX)).contains(&n);
        whole.then_some(Self(n as u32)).ok_or_else(|| format!("{n} is not a whole number"))
    }
}

/// JSON has no way to write a number that is not finite, and would quietly leave it empty.
fn finite<S: Serializer>(n: &f64, out: S) -> Result<S::Ok, S::Error> {
    match n.is_finite() {
        true => out.serialize_f64(*n),
        false => Err(serde::ser::Error::custom(format!("{n} cannot be written"))),
    }
}

pub(crate) fn finite_or_none<S: Serializer>(n: &Option<f64>, out: S) -> Result<S::Ok, S::Error> {
    match n {
        Some(n) => finite(n, out),
        None => out.serialize_none(),
    }
}

fn whole<'de, D: Deserializer<'de>>(from: D) -> Result<u32, D::Error> {
    Ok(Whole::deserialize(from)?.0)
}

fn whole_or_none<'de, D: Deserializer<'de>>(from: D) -> Result<Option<u32>, D::Error> {
    Ok(Option::<Whole>::deserialize(from)?.map(|n| n.0))
}

fn wholes<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<u32>, D::Error> {
    Ok(Vec::<Whole>::deserialize(from)?.into_iter().map(|n| n.0).collect())
}

fn level<'de, D: Deserializer<'de>>(from: D) -> Result<Option<u8>, D::Error> {
    let level = Option::<Whole>::deserialize(from)?.map(|n| u8::try_from(n.0));
    level.transpose().map_err(serde::de::Error::custom)
}

/// Declares a file type or a part of one. Optional fields are left out of the file when empty.
macro_rules! record {
    ($(#[$meta:meta])* $name:ident { $($(#[$field_meta:meta])* $field:ident : $type:ty),* $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
        #[serde(rename_all = "camelCase")]
        pub struct $name {
            $($(#[$field_meta])* pub $field: $type,)*
            /// Fields this version does not know, written back as they were read.
            #[serde(flatten)]
            pub other: Other,
        }
    };
}

/// Declares a choice between words, written in kebab case unless a word is given.
macro_rules! words {
    ($(#[$meta:meta])* $name:ident { $($(#[$word_meta:meta])* $word:ident),* $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(rename_all = "kebab-case")]
        pub enum $name { $($(#[$word_meta])* $word),* }
    };
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

fn is_false(b: &bool) -> bool {
    !b
}

// ---- workbook.json

record!(WorkbookFile {
    version: V1,
    name: String,
    /// The sheets, in order.
    sheets: Vec<SheetEntry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    names: Vec<DefinedName>,
    /// The outputs every suggestion is measured by: names or ranges.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    watched: Vec<String>,
    /// Another number after every cut and paste. An open suggestion that was made at another one may name
    /// cells that went elsewhere.
    #[serde(default, skip_serializing_if = "is_zero")]
    moves: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    kit: Option<KitPin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mode: Option<Mode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    state: Option<State>,
});

record!(SheetEntry {
    id: String,
    #[serde(default, skip_serializing_if = "is_false")]
    hidden: bool,
});

record!(DefinedName {
    name: String,
    /// A range, or a formula that starts with `=`.
    #[serde(rename = "ref")]
    refers_to: String,
    /// The id of the only sheet that can use the name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sheet: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    note: Option<String>,
});

record!(KitPin {
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    version: Option<String>,
});

words!(
    /// How Claude's changes arrive. Without one, `auto`.
    Mode { Auto, Suggest, Direct }
);
words!(
    /// Without one, `draft`.
    State { Draft, Review, Approved }
);

// ---- sheets/<id>.json

record!(
    /// Everything about a sheet that is not a cell.
    SheetSettings {
        version: V1,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        columns: Vec<Band>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        rows: Vec<Band>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        freeze: Option<Freeze>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        merges: Vec<CellRange>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        gridlines: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        print: Option<Print>,
        #[serde(
            default,
            skip_serializing_if = "Vec::is_empty",
            deserialize_with = "validations"
        )]
        validation: Vec<Item<Validation>>,
        #[serde(
            default,
            skip_serializing_if = "Vec::is_empty",
            deserialize_with = "conditionals"
        )]
        conditional: Vec<Item<Conditional>>,
    }
);

impl Default for SheetSettings {
    fn default() -> Self {
        Self {
            version: V1,
            columns: Vec::new(),
            rows: Vec::new(),
            freeze: None,
            merges: Vec::new(),
            gridlines: None,
            print: None,
            validation: Vec::new(),
            conditional: Vec::new(),
            other: Other::new(),
        }
    }
}

record!(
    /// What of a sheet is printed. Without `areas` it is all of it, and without `rows` the frozen rows
    /// repeat on every page.
    Print {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        areas: Vec<CellRange>,
        /// Rows that every page begins with, as `1:2`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rows: Option<String>,
        /// The same for columns, as `A:B`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        columns: Option<String>,
    }
);

record!(
    /// Neighbouring columns (`B:D`) or rows (`2:9`) that look the same.
    Band {
        range: String,
        /// In CSS pixels.
        #[serde(default, skip_serializing_if = "Option::is_none", serialize_with = "finite_or_none")]
        size: Option<f64>,
        /// The size came from what was typed there, and grows for longer numbers.
        #[serde(default, skip_serializing_if = "is_false")]
        auto: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        hidden: bool,
        /// Whether the filters of a table hide these rows.
        #[serde(default, skip_serializing_if = "is_false")]
        filtered: bool,
        /// The outline level, 1 to 7.
        #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "level")]
        level: Option<u8>,
        #[serde(default, skip_serializing_if = "is_false")]
        collapsed: bool,
    }
);

impl Band {
    /// The rows this is about, unless its range names one that is not on a sheet.
    pub fn rows(&self) -> Option<Lines> {
        let (a, b) = self.range.split_once(':').unwrap_or((&self.range, &self.range));
        let (a, b) = (a.parse::<u32>().ok()?, b.parse::<u32>().ok()?);
        let (first, last) = (a.min(b), a.max(b));
        let (hidden, level, collapsed) =
            (self.hidden, self.level.unwrap_or(0).min(7), self.collapsed);
        let on_sheet = first >= 1 && last <= MAX_ROWS;
        let filtered = self.filtered;
        on_sheet.then_some(Lines { first, last, hidden, filtered, level, collapsed })
    }
}

record!(Freeze {
    #[serde(default, deserialize_with = "whole")]
    rows: u32,
    #[serde(default, deserialize_with = "whole")]
    cols: u32,
});

record!(Validation {
    range: CellRange,
    #[serde(flatten)]
    rule: ValidationRule,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    allow_blank: Option<bool>,
});

/// What a cell accepts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ValidationRule {
    /// One of `values`, or of the cells in `source`, a name or a range.
    List {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        values: Option<Vec<Operand>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source: Option<String>,
        /// The choices that show on a color, by their text.
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        colors: BTreeMap<String, Hue>,
    },
    /// TRUE or FALSE, shown as a box to tick.
    Checkbox {},
    Integer(Comparison),
    Decimal(Comparison),
    Date(Comparison),
    TextLength(Comparison),
    Formula {
        formula: String,
    },
}

impl ValidationRule {
    fn fields(&self) -> &'static [&'static str] {
        match self {
            Self::List { .. } => &["type", "values", "source", "colors"],
            Self::Checkbox {} => &["type"],
            Self::Integer(_) | Self::Decimal(_) | Self::Date(_) | Self::TextLength(_) => {
                &["type", "op", "value", "to"]
            }
            Self::Formula { .. } => &["type", "formula"],
        }
    }
}

/// One rule in a list. A rule that this version cannot read is kept as it is, so it does not take
/// the rest of the sheet's settings with it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Item<T> {
    Known(T),
    Unknown(Value),
}

impl<T> Item<T> {
    pub fn known(&self) -> Option<&T> {
        match self {
            Self::Known(item) => Some(item),
            Self::Unknown(_) => None,
        }
    }
}

fn items<'de, T: DeserializeOwned, D: Deserializer<'de>>(
    from: D,
    tidy: fn(&mut T),
) -> Result<Vec<Item<T>>, D::Error> {
    let read = |value: Value| match T::deserialize(&value) {
        Ok(mut item) => {
            tidy(&mut item);
            Item::Known(item)
        }
        Err(_) => Item::Unknown(value),
    };
    Ok(Vec::<Value>::deserialize(from)?.into_iter().map(read).collect())
}

// Serde hands the fields of a flattened rule to `other` as well, which would write them twice.

fn validations<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<Item<Validation>>, D::Error> {
    items(from, |item: &mut Validation| {
        item.other.retain(|key, _| !item.rule.fields().contains(&key.as_str()));
    })
}

fn conditionals<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<Item<Conditional>>, D::Error> {
    items(from, |item: &mut Conditional| {
        item.other.retain(|key, _| !item.rule.fields().contains(&key.as_str()));
    })
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Comparison {
    pub op: Op,
    pub value: Operand,
    /// The upper end, for `between` and `notBetween`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<Operand>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Op {
    Between,
    NotBetween,
    Equal,
    NotEqual,
    Greater,
    Less,
    GreaterOrEqual,
    LessOrEqual,
}

/// A number, a text, or a formula that starts with `=`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Operand {
    Number(#[serde(serialize_with = "finite")] f64),
    Text(String),
}

record!(Conditional {
    range: CellRange,
    #[serde(flatten)]
    rule: ConditionalRule,
});

/// When and how cells look different. `style` names a style in `styles.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "rule", rename_all = "camelCase")]
pub enum ConditionalRule {
    Cell {
        #[serde(flatten)]
        when: Comparison,
        style: String,
    },
    Formula {
        formula: String,
        style: String,
    },
    ColorScale {
        stops: Vec<Stop>,
    },
    DataBar {
        color: Color,
    },
    Icons {
        set: IconSet,
        #[serde(default, skip_serializing_if = "is_false")]
        reverse: bool,
    },
}

impl ConditionalRule {
    fn fields(&self) -> &'static [&'static str] {
        match self {
            Self::Cell { .. } => &["rule", "op", "value", "to", "style"],
            Self::Formula { .. } => &["rule", "formula", "style"],
            Self::ColorScale { .. } => &["rule", "stops"],
            Self::DataBar { .. } => &["rule", "color"],
            Self::Icons { .. } => &["rule", "set", "reverse"],
        }
    }
}

record!(Stop { at: StopAt, color: Color });

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum StopAt {
    End(StopEnd),
    Number(#[serde(serialize_with = "finite")] f64),
    Percentile {
        #[serde(serialize_with = "finite")]
        percentile: f64,
        #[serde(flatten)]
        other: Other,
    },
}

words!(StopEnd { Min, Max });
words!(IconSet { Arrows3, Arrows5, Lights3, Signs3, Flags3, Ratings5 });

// ---- styles.json

record!(
    Styles {
        version: V1,
        /// Number formats by name, as Excel codes.
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        formats: BTreeMap<String, String>,
        /// Direct formatting by name.
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        styles: BTreeMap<String, CellStyle>,
    }
);

impl Default for Styles {
    fn default() -> Self {
        Self { version: V1, formats: BTreeMap::new(), styles: BTreeMap::new(), other: Other::new() }
    }
}

// ---- tables/<id>.json

record!(Table {
    version: V1,
    name: String,
    /// The whole table, with its header row and its totals row if it has one.
    #[serde(rename = "ref")]
    range: String,
    columns: Vec<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    totals: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    banded: Option<bool>,
    /// Which rows show, at most one for each column. The rows that fail one are `filtered` in the
    /// sheet's settings. None of them compares with a cell.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    filters: Vec<PivotFilter>,
});

// ---- charts/<id>.json

record!(Chart {
    version: V1,
    #[serde(rename = "type")]
    kind: ChartKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    subtitle: Option<String>,
    /// Where it floats. A chart that only dashboards show has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    place: Option<Place>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    categories: Option<String>,
    series: Vec<Series>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    axes: Option<Axes>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    legend: Option<Legend>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source: Option<String>,
    /// What a screen reader says. Without it, the title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    alt: Option<String>,
});

words!(ChartKind {
    Column,
    ColumnStacked,
    #[serde(rename = "column-stacked-100")]
    ColumnStacked100,
    Bar,
    BarStacked,
    #[serde(rename = "bar-stacked-100")]
    BarStacked100,
    Line,
    Area,
    AreaStacked,
    Combo,
    Scatter,
    Pie,
    Doughnut,
    Waterfall
});

record!(
    /// Where a chart floats: its top left cell, and its size in CSS pixels.
    Place {
        sheet: String,
        cell: CellPos,
        #[serde(serialize_with = "finite")]
        width: f64,
        #[serde(serialize_with = "finite")]
        height: f64
    }
);

record!(Series {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<SeriesName>,
    /// A range, as are `x` and the chart's `categories`.
    values: String,
    /// Scatter charts only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    x: Option<String>,
    /// Combo charts only.
    #[serde(default, rename = "as", skip_serializing_if = "Option::is_none")]
    drawn_as: Option<SeriesKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    axis: Option<AxisSide>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    color: Option<Color>,
    #[serde(default, skip_serializing_if = "is_false")]
    labels: bool,
    /// The points to stand out, counted from 1.
    #[serde(default, skip_serializing_if = "Vec::is_empty", deserialize_with = "wholes")]
    highlight: Vec<u32>,
    /// The colours of a pie's slices that have one of their own, by their place from 1.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    slices: BTreeMap<u32, Color>,
    /// Waterfall charts only: the cells of `values` that hold a total. Every other one is a step from the
    /// level that the one before it reached.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    totals: Vec<String>,
    /// The direction that is good. A waterfall takes up unless it says down, as for costs. Columns and bars
    /// that say it are coloured as good on one side of zero and as bad on the other.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    good: Option<Way>,
});

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SeriesName {
    Text(String),
    Cell {
        #[serde(rename = "ref")]
        range: String,
        #[serde(flatten)]
        other: Other,
    },
}

impl SeriesName {
    /// The cell that holds the words, if one does.
    pub fn cell(&self) -> Option<&str> {
        match self {
            Self::Cell { range, .. } => Some(range),
            Self::Text(_) => None,
        }
    }
}

words!(SeriesKind { Column, Line, Area });
words!(AxisSide { Primary, Secondary });
words!(Way { Up, Down });
words!(Legend { None, Top, Right, Bottom });

record!(Axes {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    category: Option<Axis>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    value: Option<Axis>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    secondary: Option<Axis>,
});

record!(Axis {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    /// A number format's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    format: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", serialize_with = "finite_or_none")]
    min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none", serialize_with = "finite_or_none")]
    max: Option<f64>,
    #[serde(default, skip_serializing_if = "is_false")]
    hidden: bool,
});

// ---- dashboards/<id>.json

/// Words of a dashboard: text, or the cell that holds them.
pub type Words = SeriesName;

record!(
    /// How a sheet shows as a dashboard. It has the sheet's id. Ranges are written with their sheet.
    Dashboard {
        version: V1,
        /// The sheet's name, when it has none of its own.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<Words>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subtitle: Option<Words>,
        /// The one thing to remember, in a sentence.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        takeaway: Option<Words>,
        #[serde(default, skip_serializing_if = "Vec::is_empty", deserialize_with = "filters")]
        filters: Vec<Item<Filter>>,
        /// The assumptions that a person tries other values of.
        #[serde(default, skip_serializing_if = "Vec::is_empty", deserialize_with = "knobs")]
        controls: Vec<Item<Knob>>,
        /// In reading order.
        #[serde(default, deserialize_with = "tiles")]
        tiles: Vec<Item<Tile>>,
    }
);

record!(
    /// An input cell that a person sets with a control.
    Filter {
        cell: String,
        /// The end of the span, for `dates`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<String>,
        control: Control,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<Words>,
        /// The table columns it filters, such as `Stations[Region]`. They give a choice its options, and
        /// table tiles show only the rows that match.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        columns: Vec<String>,
        /// The cells that list the options of a choice, instead of its first column.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        options: Option<String>,
    }
);

record!(
    /// An input cell that a person tries other values in, within limits.
    Knob {
        cell: String,
        control: KnobKind,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<Words>,
        #[serde(default, skip_serializing_if = "Option::is_none", serialize_with = "finite_or_none")]
        min: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none", serialize_with = "finite_or_none")]
        max: Option<f64>,
        /// Values are whole steps from `min`, or from zero without one.
        #[serde(default, skip_serializing_if = "Option::is_none", serialize_with = "finite_or_none")]
        step: Option<f64>,
        /// What a choice can be.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        options: Option<Options>,
        /// What Reset puts back. Without one, it is what the cell holds when the control is first used.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        start: Option<InputValue>,
    }
);

words!(KnobKind { Slider, Number, Choice, Toggle });

/// The options of a choice: the values themselves, or the cells that list them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Options {
    Cells(String),
    Values(Vec<InputValue>),
}

impl Dashboard {
    /// Every range or table that it shows, or that decides what it shows. The cell of a filter is one
    /// only when a table tile follows the filter: otherwise it matters through the formulas that read it.
    pub fn ranges(&self) -> Vec<&str> {
        fn cell(words: &Option<Words>) -> Option<&str> {
            words.as_ref().and_then(Words::cell)
        }
        let mut out: Vec<&str> =
            [&self.title, &self.subtitle, &self.takeaway].into_iter().filter_map(cell).collect();
        let tables: Vec<&str> = self
            .tiles
            .iter()
            .filter_map(Item::known)
            .filter_map(|tile| match &tile.kind {
                TileKind::Table { source, .. } => Some(source.as_str()),
                _ => None,
            })
            .collect();
        for filter in self.filters.iter().filter_map(Item::known) {
            let followed = filter.columns.iter().any(|column| {
                let of = column.split_once('[').map_or(column.as_str(), |(table, _)| table);
                tables.iter().any(|table| table.eq_ignore_ascii_case(of))
            });
            if followed {
                out.push(&filter.cell);
                out.extend(filter.to.as_deref());
            }
            out.extend(filter.options.as_deref());
            out.extend(cell(&filter.label));
            out.extend(filter.columns.iter().map(String::as_str));
        }
        for knob in self.controls.iter().filter_map(Item::known) {
            // Its cell matters through the formulas that read it.
            if let Some(Options::Cells(cells)) = &knob.options {
                out.push(cells);
            }
            out.extend(cell(&knob.label));
        }
        for tile in self.tiles.iter().filter_map(Item::known) {
            out.extend(cell(&tile.title));
            match &tile.kind {
                TileKind::Kpi { value, compare, trend, .. } => {
                    out.push(value);
                    out.extend(trend.as_deref());
                    if let Some(compare) = compare {
                        out.push(&compare.to);
                        out.extend(cell(&compare.label));
                    }
                }
                TileKind::Table { source, .. } => out.push(source),
                TileKind::Note { text } => out.extend(text.cell()),
                TileKind::Chart { .. } => {}
            }
        }
        out
    }
}

words!(Control { Choice, Dates, Toggle });

record!(Tile {
    /// Its own within the dashboard, for links and comments.
    id: String,
    /// In columns of twelve.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "whole_or_none")]
    width: Option<u32>,
    /// In rows.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "whole_or_none")]
    height: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    title: Option<Words>,
    #[serde(flatten)]
    kind: TileKind,
});

/// What a tile shows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum TileKind {
    /// One number, how it compares, and how it moved.
    Kpi {
        value: String,
        /// A number format's name. Without one, the cell's.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        format: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        compare: Option<Compare>,
        /// Which way is good. Without it a change has no colour.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        good: Option<Good>,
        /// The cells of a small line, oldest first.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trend: Option<String>,
    },
    /// A chart, by its id.
    Chart {
        chart: String,
    },
    /// Rows of a table or of a range whose first row is its header.
    Table {
        source: String,
        /// The columns to show, by name and in order. Without any, all of them.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        columns: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sort: Option<Sort>,
        /// The most rows to show before "Show all".
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "whole_or_none"
        )]
        rows: Option<u32>,
    },
    Note {
        text: Words,
    },
}

impl TileKind {
    fn fields(&self) -> &'static [&'static str] {
        match self {
            Self::Kpi { .. } => &["type", "value", "format", "compare", "good", "trend"],
            Self::Chart { .. } => &["type", "chart"],
            Self::Table { .. } => &["type", "source", "columns", "sort", "rows"],
            Self::Note { .. } => &["type", "text"],
        }
    }
}

record!(Compare {
    /// The cell to compare with.
    to: String,
    /// What it is, such as `budget`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    label: Option<Words>,
    /// Without one, `percent`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    show: Option<Difference>,
});

words!(
    /// How a comparison is written: the change in percent, the change itself, or the other value.
    Difference { Percent, Change, Value }
);
words!(Good { Up, Down });

record!(Sort {
    column: String,
    #[serde(default, skip_serializing_if = "is_false")]
    descending: bool,
});

fn filters<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<Item<Filter>>, D::Error> {
    items(from, |_| ())
}

fn knobs<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<Item<Knob>>, D::Error> {
    items(from, |_| ())
}

fn tiles<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<Item<Tile>>, D::Error> {
    items(from, |item: &mut Tile| {
        item.other.retain(|key, _| !item.kind.fields().contains(&key.as_str()));
    })
}

// ---- data/<id>.json

record!(
    /// A file of the project whose rows the workbook reads. The rows stay in that file.
    DataSource {
        version: V1,
        /// What formulas and pivots call it.
        name: String,
        source: SourceFile,
        columns: Vec<DataColumn>,
        /// Texts that stand for an empty value, such as `n/a`.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        empty: Vec<String>,
        /// Whether a person has agreed to the types of the columns.
        #[serde(default, skip_serializing_if = "is_false")]
        confirmed: bool,
        /// The cell its header starts at, such as `Trips!A1`. Without it no sheet shows the rows.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<String>,
        /// The most rows a sheet shows.
        #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "whole_or_none")]
        rows: Option<u32>,
    }
);

record!(SourceFile {
    /// From the root of the project.
    path: String,
    format: SourceFormat,
    /// Between the values of a CSV file. Without one, a comma, or a tab in a TSV file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    delimiter: Option<char>,
    /// The decimal mark of the numbers in a CSV file. Without one, a point.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    decimal: Option<char>,
    /// The rows above the header that are not data.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "whole_or_none")]
    skip: Option<u32>,
    /// The sheet of an Excel workbook. Without one, the first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sheet: Option<String>,
});

words!(SourceFormat { Csv, Tsv, Parquet, Xlsx });

record!(DataColumn {
    name: String,
    /// Its name in the file, when that is another one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    from: Option<String>,
    #[serde(rename = "type")]
    kind: DataType,
    /// What comes first in a date such as 03/04/2027.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    order: Option<DateOrder>,
    /// A number format's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    format: Option<String>,
});

words!(DataType { Number, Text, Boolean, Date });
words!(DateOrder { Dmy, Mdy });

// ---- pivots/<id>.json

record!(
    /// A table or a linked source, summarised.
    Pivot {
        version: V1,
        name: String,
        /// The name of a table or of a linked source.
        source: String,
        /// The cell its header starts at, such as `Summary!A3`.
        at: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        rows: Vec<PivotField>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        columns: Vec<PivotField>,
        values: Vec<PivotValue>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        filters: Vec<PivotFilter>,
        /// Whether it ends in a row, and with columns a column, for everything together.
        #[serde(default, skip_serializing_if = "is_false")]
        totals: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sort: Option<PivotSort>,
        /// The most rows it has. The others become one row named Other.
        #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "whole_or_none")]
        top: Option<u32>,
    }
);

impl Pivot {
    /// The cells and names that its filters read.
    pub fn reads(&self) -> impl Iterator<Item = &str> {
        let values = self.filters.iter().flat_map(|f| [Some(&f.value), f.to.as_ref()]).flatten();
        values.filter_map(|value| match value {
            FilterValue::Cell { cell } => Some(cell.as_str()),
            _ => None,
        })
    }

    /// Every column of its source that it names.
    pub fn uses(&self) -> impl Iterator<Item = &str> {
        let fields = self.rows.iter().chain(&self.columns).map(|f| f.column.as_str());
        let values = self.values.iter().filter_map(|v| v.column.as_deref());
        fields.chain(values).chain(self.filters.iter().map(|f| f.column.as_str()))
    }
}

record!(PivotField {
    column: String,
    /// The length of the periods that dates are put together in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    by: Option<Period>,
    /// Its header. Without one, the column's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    label: Option<String>,
});

words!(Period { Day, Week, Month, Quarter, Year });

record!(PivotValue {
    /// Only a count can go without one: it counts the rows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    column: Option<String>,
    #[serde(rename = "as")]
    how: Aggregate,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    format: Option<String>,
});

words!(Aggregate {
    Sum,
    Count,
    /// How many different values there are.
    Distinct,
    Average,
    Min,
    Max,
    /// The sum as a part of the sum of everything.
    Share
});

record!(PivotFilter {
    column: String,
    op: Op,
    value: FilterValue,
    /// The upper end, for `between` and `notBetween`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    to: Option<FilterValue>,
});

/// What a filter compares with. A cell that is empty turns its filter off.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum FilterValue {
    Cell {
        /// A cell or a name.
        #[serde(rename = "ref")]
        cell: String,
    },
    /// Any of them, for `equal`; none of them, for `notEqual`.
    List(Vec<InputValue>),
    One(InputValue),
}

record!(PivotSort {
    /// The header of the value to sort the rows by.
    by: String,
    #[serde(default, skip_serializing_if = "is_false")]
    descending: bool,
});

// ---- scenarios/<id>.json

record!(Scenario {
    version: V1,
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    note: Option<String>,
    /// Its place among the scenarios. Those without one come first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    order: Option<u32>,
    overrides: Vec<Override>,
});

record!(Override {
    /// A name or a range.
    #[serde(rename = "ref")]
    cell: String,
    /// `<sheet id>/<row id>/<column id>` of a cell that `ref` gives by its address, which it goes before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    value: InputValue,
});

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum InputValue {
    Number(#[serde(serialize_with = "finite")] f64),
    Bool(bool),
    Text(String),
    Date {
        date: crate::Date,
        #[serde(flatten)]
        other: Other,
    },
}

// ---- walkthroughs/<id>.json

record!(
    /// Places in the workbook that a person is led through, with a few words on each.
    Walkthrough {
        version: V1,
        name: String,
        stops: Vec<WalkStop>,
    }
);

record!(WalkStop {
    /// What lights up: ranges, names and tables, `chart:<id>` or `tile:<sheet id>/<tile id>`.
    at: Vec<String>,
    /// Plain text, in which `[words](Plan!B4)` shows the value of a cell.
    say: String,
});

// ---- comments/<id>.json

record!(Thread {
    version: V1,
    status: Status,
    /// None for a comment on the whole workbook.
    anchors: Vec<Anchor>,
    comments: Vec<Comment>,
});

words!(Status { Open, Resolved });

record!(
    /// The range a thread is on, by the ids of the rows and columns at its corners.
    Anchor {
        sheet: String,
        from: (String, String),
        to: (String, String),
        /// Where it was when the thread began, in case the ids are gone.
        a1: CellRange,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        formula: Option<String>,
    }
);

record!(Comment {
    id: String,
    author: Author,
    body: String,
    /// RFC 3339, UTC.
    created_at: String,
    /// Sent with Ask Claude, so it waits on Claude whatever it says.
    #[serde(default, skip_serializing_if = "is_false")]
    to_claude: bool,
});

record!(Author { kind: AuthorKind, name: String });
words!(AuthorKind { Person, Claude });

impl Author {
    pub fn claude() -> Self {
        Self { kind: AuthorKind::Claude, name: "Claude".into(), other: Other::new() }
    }

    pub fn person(name: String) -> Self {
        Self { kind: AuthorKind::Person, name, other: Other::new() }
    }

    pub fn is_claude(&self) -> bool {
        self.kind == AuthorKind::Claude
    }
}

// ---- suggestions/<id>.json

record!(
    /// Changes that wait for the person to take or leave them.
    Suggestion {
        version: V1,
        author: Author,
        /// RFC 3339, UTC.
        created_at: String,
        /// One plain line, shown with the changes.
        reason: String,
        /// Suggestions made for one request share a batch.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        batch: Option<String>,
        /// The sheets the changes name, by id, as they were when the changes were written.
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        frame: BTreeMap<String, Frame>,
        /// The defined names and tables that the changes use. Without them in the workbook, a change
        /// that does cannot be taken.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        names: Vec<String>,
        /// What `moves` was in `workbook.json`.
        #[serde(default, skip_serializing_if = "is_zero")]
        moves: u64,
        #[serde(deserialize_with = "proposed")]
        changes: Vec<Item<Proposed>>,
    }
);

record!(
    /// A sheet's name and the ids of its rows and columns, as in the header of its `.cells` file. They
    /// say which cells the addresses beside them mean, wherever those are now. The lists go as far as
    /// the sheet did: a cell past them is on a row that had no id of its own yet.
    Frame {
        name: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        rows: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        cols: String,
    }
);

/// One change of a suggestion. No `before` means it is new, and no `after` that it goes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Proposed {
    /// The cells of a range on a sheet, given by its id. The lines are those of a `.cells` file.
    Cells { sheet: String, range: CellRange, before: Vec<String>, after: Vec<String> },
    /// A new sheet, after the others.
    Sheet { sheet: String, name: String, after: Vec<String> },
    Name {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<DefinedName>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<DefinedName>,
    },
    /// Another file of the folder, such as `charts/profit.json`.
    File {
        file: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<Value>,
    },
    /// An entry of `formats` or `styles` in `styles.json`.
    Style {
        list: String,
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<Value>,
    },
    /// Whether an output is one of the watched ones, by its name or range.
    Watched {
        output: String,
        #[serde(default)]
        before: bool,
        #[serde(default)]
        after: bool,
    },
    /// Another field of `workbook.json`.
    Workbook {
        field: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<Value>,
    },
    /// Rows, columns or a whole sheet that are put in, taken out, moved or renamed. It is done to the
    /// workbook as it is when it is taken, so what others wrote since goes along.
    Arrange { sheet: String, edit: Arrangement },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Line {
    Rows,
    Columns,
}

/// What is done to the rows, the columns or the place of a sheet. Lines are counted from 1.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "lowercase", deny_unknown_fields)]
pub enum Arrangement {
    /// Puts `count` empty lines before the one at `at`. `after` is what is typed in them then, as lines of
    /// a `.cells` file for the sheet with the new ones in it.
    Insert {
        lines: Line,
        at: u32,
        count: u32,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        after: Vec<String>,
    },
    /// Takes the lines from one to another out, which hold `before`.
    Delete {
        lines: Line,
        from: u32,
        to: u32,
        before: Vec<String>,
    },
    /// Moves the lines from one to another in front of the one at `at`.
    Move {
        lines: Line,
        from: u32,
        to: u32,
        at: u32,
    },
    Rename {
        before: String,
        after: String,
    },
    /// Gives the sheet another place among the sheets.
    Place {
        to: u32,
    },
    Hide {
        hidden: bool,
    },
    /// Takes the sheet away, which holds `before`.
    Remove {
        before: Vec<String>,
    },
    /// Puts the rows of `range` in another order. With a table, by its id, those are its rows then.
    Sort {
        range: CellRange,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        table: Option<String>,
        by: Vec<SortBy>,
    },
    /// Changes the table with this id, which is called `name` and has the cells in `range`.
    Table {
        table: String,
        name: String,
        range: CellRange,
        to: TableChange,
    },
}

/// The name of a table's column, or the letter of one of the sheet.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SortBy {
    pub column: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub descending: bool,
}

/// What becomes of a table. What is left out stays.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TableChange {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<CellRange>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub totals: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub banded: Option<bool>,
    /// Its cells stay, and are plain cells then.
    #[serde(default, skip_serializing_if = "is_false")]
    pub remove: bool,
}

fn proposed<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<Item<Proposed>>, D::Error> {
    items(from, |_| {})
}

// ---- publish/<name>.json

record!(
    /// The `sheet-range.v1` format, a contract with other canvases.
    PublishedRange {
        format: RangeV1,
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        source: RangeSource,
        columns: Vec<PublishedColumn>,
        rows: Vec<Vec<PublishedValue>>,
        /// A number format for single cells, where the column's does not apply.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        formats: Option<Vec<Vec<Option<String>>>>,
    }
);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RangeV1 {
    #[serde(rename = "sheet-range.v1")]
    SheetRange,
}

record!(RangeSource {
    workbook: String,
    range: String,
    hash: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    commit: Option<String>,
});

record!(PublishedColumn {
    name: String,
    #[serde(rename = "type")]
    kind: ColumnKind,
    /// An Excel number format code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    format: Option<String>,
});

words!(ColumnKind { Number, Text, Boolean, Date, Mixed });

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PublishedValue {
    Blank,
    Number(#[serde(serialize_with = "finite_or_error")] f64),
    Bool(bool),
    Text(String),
    Date {
        date: crate::Date,
        #[serde(flatten)]
        other: Other,
    },
    Error {
        error: ErrorCode,
        #[serde(flatten)]
        other: Other,
    },
}
