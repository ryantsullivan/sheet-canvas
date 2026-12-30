//! What a cell looks like: its role, direct formatting, colours and number formats, as written in
//! the workbook files (`docs/FORMAT.md`) and in a kit's sheet add-on (`docs/KITS.md`).

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

/// What a cell is for. The kit decides how each role looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// A value a person may change.
    Input,
    /// A formula.
    Calc,
    /// A result the workbook exists to give.
    Output,
    /// A formula that only brings a value from elsewhere.
    Link,
    /// A formula that is `TRUE` when all is well.
    Check,
    Label,
    Header,
    /// A sum of the cells above or beside it.
    Total,
}

impl Role {
    pub const ALL: [Role; 8] = [
        Role::Input,
        Role::Calc,
        Role::Output,
        Role::Link,
        Role::Check,
        Role::Label,
        Role::Header,
        Role::Total,
    ];

    /// The name used in `.cells` files after `@`.
    pub fn name(self) -> &'static str {
        match self {
            Role::Input => "input",
            Role::Calc => "calc",
            Role::Output => "output",
            Role::Link => "link",
            Role::Check => "check",
            Role::Label => "label",
            Role::Header => "header",
            Role::Total => "total",
        }
    }
}

impl fmt::Display for Role {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl FromStr for Role {
    type Err = ();

    fn from_str(name: &str) -> Result<Self, ()> {
        Role::ALL.into_iter().find(|role| role.name() == name).ok_or(())
    }
}

/// A colour with a fixed value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    /// The colour some way from this one to another.
    pub fn toward(self, to: Rgb, part: f64) -> Rgb {
        let mix =
            |a: u8, b: u8| (f64::from(a) + (f64::from(b) - f64::from(a)) * part).round() as u8;
        Rgb(mix(self.0, to.0), mix(self.1, to.1), mix(self.2, to.2))
    }
}

impl fmt::Display for Rgb {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{:02x}{:02x}{:02x}", self.0, self.1, self.2)
    }
}

impl FromStr for Rgb {
    type Err = ();

    /// Reads `#rrggbb`.
    fn from_str(text: &str) -> Result<Self, ()> {
        let hex = text.strip_prefix('#').ok_or(())?;
        if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(());
        }
        let n = u32::from_str_radix(hex, 16).map_err(|_| ())?;
        Ok(Rgb((n >> 16) as u8, (n >> 8) as u8, n as u8))
    }
}

/// A color that a choice of a list shows on. Each is one tint in the light theme and another in the dark
/// one, and the text's own color reads well on all of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Hue {
    Gray,
    Red,
    Orange,
    Yellow,
    Green,
    Teal,
    Blue,
    Purple,
    Pink,
}

impl Hue {
    pub const ALL: [Hue; 9] = [
        Hue::Gray,
        Hue::Red,
        Hue::Orange,
        Hue::Yellow,
        Hue::Green,
        Hue::Teal,
        Hue::Blue,
        Hue::Purple,
        Hue::Pink,
    ];

    /// The tint on a surface. `HUES` in `grid/src/marks.ts` has the same colors.
    pub fn on(self, surface: Rgb) -> Rgb {
        let base = match self {
            Hue::Gray => Rgb(107, 114, 128),
            Hue::Red => Rgb(239, 68, 68),
            Hue::Orange => Rgb(249, 115, 22),
            Hue::Yellow => Rgb(234, 179, 8),
            Hue::Green => Rgb(34, 160, 80),
            Hue::Teal => Rgb(13, 160, 170),
            Hue::Blue => Rgb(59, 110, 246),
            Hue::Purple => Rgb(139, 80, 240),
            Hue::Pink => Rgb(236, 72, 153),
        };
        surface.toward(base, 0.28)
    }
}

/// A colour as the files write it: the name of a kit token, such as `accent`, which follows the kit
/// and the theme, or a fixed `#rrggbb`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum Color {
    Token(String),
    Fixed(Rgb),
}

impl Color {
    pub fn token(name: &str) -> Self {
        Color::Token(name.to_string())
    }
}

impl TryFrom<String> for Color {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        if let Ok(rgb) = text.parse() {
            return Ok(Color::Fixed(rgb));
        }
        let named = text.starts_with(|c: char| c.is_ascii_lowercase())
            && text.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        if named {
            Ok(Color::Token(text))
        } else {
            Err(format!(
                "`{text}` is not a color: use a kit token name, such as accent, or #rrggbb"
            ))
        }
    }
}

impl From<Color> for String {
    fn from(color: Color) -> String {
        color.to_string()
    }
}

impl fmt::Display for Color {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Color::Token(name) => f.write_str(name),
            Color::Fixed(rgb) => rgb.fmt(f),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Align {
    Left,
    Center,
    Right,
    Fill,
    Justify,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Vertical {
    Top,
    Middle,
    Bottom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Line {
    Thin,
    Medium,
    Thick,
    Dashed,
    Dotted,
    Double,
}

/// One side of a cell's border. Without a colour it is drawn in the text colour.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Edge {
    pub line: Line,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
    /// Fields this version does not know. They are written back as they were read.
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Border {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top: Option<Edge>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub right: Option<Edge>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bottom: Option<Edge>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left: Option<Edge>,
    /// Fields this version does not know. They are written back as they were read.
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

fn read_size<'de, D: Deserializer<'de>>(from: D) -> Result<Option<f64>, D::Error> {
    match Option::<f64>::deserialize(from)? {
        Some(size) if !(size > 0.0 && size <= 409.0) => {
            Err(serde::de::Error::custom("size must be above 0 and at most 409"))
        }
        size => Ok(size),
    }
}

fn read_indent<'de, D: Deserializer<'de>>(from: D) -> Result<Option<u8>, D::Error> {
    match Option::<f64>::deserialize(from)? {
        Some(indent) if indent.fract() != 0.0 || !(0.0..=15.0).contains(&indent) => {
            Err(serde::de::Error::custom("indent must be a whole number from 0 to 15"))
        }
        indent => Ok(indent.map(|n| n as u8)),
    }
}

/// How a cell is drawn. Everything is optional, and what is left out keeps the value below it: a
/// direct style sits on the role's style, which sits on the kit's cell font and text colour.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CellStyle {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bold: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub italic: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub underline: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub strike: Option<bool>,
    /// In points, as in Excel: above 0 and at most 409.
    #[serde(
        deserialize_with = "read_size",
        serialize_with = "crate::files::finite_or_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub size: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fill: Option<Color>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub align: Option<Align>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vertical: Option<Vertical>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wrap: Option<bool>,
    /// 0 to 15, as in Excel.
    #[serde(deserialize_with = "read_indent", skip_serializing_if = "Option::is_none")]
    pub indent: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub border: Option<Border>,
    /// Fields this version does not know. They are written back as they were read.
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

impl CellStyle {
    /// This style with `over` on top. Border sides are merged one by one.
    pub fn with(&self, over: &CellStyle) -> CellStyle {
        let border = match (&self.border, &over.border) {
            (Some(base), Some(over)) => Some(Border {
                top: over.top.clone().or_else(|| base.top.clone()),
                right: over.right.clone().or_else(|| base.right.clone()),
                bottom: over.bottom.clone().or_else(|| base.bottom.clone()),
                left: over.left.clone().or_else(|| base.left.clone()),
                other: both(&base.other, &over.other),
            }),
            (base, over) => over.clone().or_else(|| base.clone()),
        };
        CellStyle {
            bold: over.bold.or(self.bold),
            italic: over.italic.or(self.italic),
            underline: over.underline.or(self.underline),
            strike: over.strike.or(self.strike),
            size: over.size.or(self.size),
            color: over.color.clone().or_else(|| self.color.clone()),
            fill: over.fill.clone().or_else(|| self.fill.clone()),
            align: over.align.or(self.align),
            vertical: over.vertical.or(self.vertical),
            wrap: over.wrap.or(self.wrap),
            indent: over.indent.or(self.indent),
            border,
            other: both(&self.other, &over.other),
        }
    }

    /// The fields this version does not know, as paths such as `border.top.glow`, to report.
    pub fn unknown(&self) -> Vec<String> {
        let mut found: Vec<String> = self.other.keys().cloned().collect();
        if let Some(border) = &self.border {
            found.extend(border.other.keys().map(|key| format!("border.{key}")));
            let sides = [
                ("top", &border.top),
                ("right", &border.right),
                ("bottom", &border.bottom),
                ("left", &border.left),
            ];
            for (side, edge) in sides {
                let keys = edge.iter().flat_map(|edge| edge.other.keys());
                found.extend(keys.map(|key| format!("border.{side}.{key}")));
            }
        }
        found
    }
}

fn both(base: &Map<String, Value>, over: &Map<String, Value>) -> Map<String, Value> {
    base.iter().chain(over).map(|(key, value)| (key.clone(), value.clone())).collect()
}

/// The number formats every workbook can name after `fmt:`, with their Excel codes. A kit can give
/// a name another code, and a workbook's `styles.json` has the last word.
pub const BUILTIN_FORMATS: [(&str, &str); 14] = [
    ("general", "General"),
    ("integer", "#,##0"),
    ("decimal1", "#,##0.0"),
    ("decimal2", "#,##0.00"),
    ("percent0", "0%"),
    ("percent1", "0.0%"),
    ("multiple", "0.0\"x\""),
    ("currency0", "$#,##0"),
    ("currency2", "$#,##0.00"),
    ("date", "yyyy-mm-dd"),
    ("month", "mmm yyyy"),
    ("year", "0"),
    ("datetime", "yyyy-mm-dd hh:mm"),
    ("text", "@"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_are_token_names_or_hex() {
        let read = |text: &str| serde_json::from_value::<Color>(text.into());
        assert_eq!(read("accent-soft").unwrap(), Color::token("accent-soft"));
        assert_eq!(read("#2B5a87").unwrap(), Color::Fixed(Rgb(0x2b, 0x5a, 0x87)));
        assert_eq!(read("#2B5a87").unwrap().to_string(), "#2b5a87");
        for bad in ["", "Accent", "#fff", "rgb(0,0,0)", "#+12345", "3d"] {
            assert!(read(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_style_on_top_changes_only_what_it_names() {
        let read = |json| serde_json::from_str::<CellStyle>(json).unwrap();
        let total = read(r#"{"bold":true,"border":{"top":{"line":"thin"}}}"#);
        let loss = read(r#"{"color":"danger","border":{"bottom":{"line":"double"}}}"#);
        assert_eq!(
            serde_json::to_string(&total.with(&loss)).unwrap(),
            r#"{"bold":true,"color":"danger","border":{"top":{"line":"thin"},"bottom":{"line":"double"}}}"#
        );
    }

    #[test]
    fn unknown_fields_are_kept_and_named() {
        let json = r#"{"bold":true,"border":{"top":{"line":"thin","glow":1},"radius":2},"colour":"danger"}"#;
        let style: CellStyle = serde_json::from_str(json).unwrap();
        assert_eq!(serde_json::to_string(&style).unwrap(), json);
        assert_eq!(style.unknown(), ["colour", "border.radius", "border.top.glow"]);
        assert_eq!(CellStyle::default().with(&style), style);
    }

    #[test]
    fn sizes_and_indents_stay_in_excels_range() {
        let read = |json| serde_json::from_str::<CellStyle>(json).is_ok();
        for good in [r#"{"size":409}"#, r#"{"size":0.5}"#, r#"{"indent":15}"#, r#"{"indent":0}"#] {
            assert!(read(good), "{good}");
        }
        for bad in [r#"{"size":0}"#, r#"{"size":410}"#, r#"{"indent":16}"#, r#"{"indent":1.5}"#] {
            assert!(!read(bad), "{bad}");
        }
    }

    #[test]
    fn roles_read_back_from_their_names() {
        for role in Role::ALL {
            assert_eq!(role.name().parse(), Ok(role));
            assert_eq!(serde_json::to_value(role).unwrap(), role.name());
        }
    }

    #[test]
    fn the_built_in_formats_match_the_format_document() {
        let doc = include_str!("../../../docs/FORMAT.md");
        let table: Vec<&str> = doc.lines().filter(|l| l.starts_with("| `")).collect();
        for (name, code) in BUILTIN_FORMATS {
            let listed = table.iter().any(|line| {
                let cells: Vec<&str> = line.split('|').map(str::trim).collect();
                cells.windows(2).any(|w| w == [format!("`{name}`"), format!("`{code}`")])
            });
            assert!(listed, "{name} {code} is not in docs/FORMAT.md");
        }
    }
}
