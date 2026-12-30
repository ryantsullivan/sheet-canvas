//! A kit ready to use on a workbook: its cell styles, formats, chart style and rules, complete
//! whatever the kit left out.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sheet_model::style::{BUILTIN_FORMATS, CellStyle, Color, Edge, Rgb, Role};

use crate::addon::{Addon, Legend, RULES, Severity, TitleStyle, size};
use crate::color::{contrast, difference, parse};

const NEUTRAL_KIT: &str = include_str!("../../../kits/neutral/kit.json");
const NEUTRAL_ADDON: &str = include_str!("../../../kits/neutral/canvases/sheet/sheet.json");
const NEUTRAL_REVIEWER: &str = include_str!("../../../kits/neutral/canvases/sheet/reviewer.md");
const NEUTRAL_LIGHT: &str = include_str!("../../../vendor/canvas-design/tokens/color.light.json");
const NEUTRAL_DARK: &str = include_str!("../../../vendor/canvas-design/tokens/color.dark.json");

/// The least contrast text may have on its cell, from WCAG 2.2 AA.
const TEXT_CONTRAST: f64 = 4.5;
/// The least distance in Oklab at which two text colours are told apart at a glance.
const TOLD_APART: f64 = 0.13;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    /// Also the theme of every export.
    Light,
    Dark,
}

impl Theme {
    pub const ALL: [Theme; 2] = [Theme::Light, Theme::Dark];
}

/// The parts of a kit that sheets need. The caller reads the files, so this crate never does.
pub struct KitSource<'a> {
    pub id: &'a str,
    pub label: &'a str,
    pub version: &'a str,
    /// The kit's colour token files as JSON, merged over the neutral ones or not.
    pub light: &'a Value,
    pub dark: &'a Value,
    /// The kit's `font.sans` family, when it sets one.
    pub sans: Option<&'a str>,
    /// `sheet.json`, when the kit has a sheet add-on.
    pub addon: Option<&'a str>,
}

/// The font of cells that name no other.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CellFont {
    /// The family the canvas and pictures draw with.
    pub family: String,
    /// The family written into `.xlsx`: one that people who open the file have.
    pub excel: String,
    /// In points.
    pub size: f64,
    /// `.ttf` files for pictures, relative to the add-on's folder. `None` means the ones that ship
    /// with the neutral kit, in `kits/neutral/canvases/sheet`.
    pub files: Option<Vec<String>>,
}

/// How charts look where the chart itself does not say.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChartStyle {
    /// Series colours, in order.
    pub palette: Vec<Color>,
    /// A point that stands out, and the others beside it.
    pub highlight: Color,
    pub muted: Color,
    /// Labels, axis titles and the legend.
    pub text: Color,
    pub title: TitleStyle,
    /// The category axis line.
    pub axis: Color,
    /// `None` draws no gridlines.
    pub gridlines: Option<Color>,
    /// Text size in points.
    pub size: f64,
    /// Points.
    pub line_width: f64,
    /// The gap between groups of columns, as a percentage of a column's width, as in Excel.
    pub gap: u16,
    pub legend: Legend,
    /// Above this many series, audit suggests splitting the chart.
    pub max_series: u16,
}

/// The twelve colours of an Excel theme, in the light theme.
#[derive(Clone, Debug, PartialEq)]
pub struct ExcelTheme {
    pub dark1: Rgb,
    pub light1: Rgb,
    pub dark2: Rgb,
    pub light2: Rgb,
    pub accents: [Rgb; 6],
    pub link: Rgb,
    pub followed_link: Rgb,
}

/// Everything sheets take from a kit. Serializes for the page; colours stay token names there, with
/// their values per theme in `colors`, and the page's own engine reads it back.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SheetKit {
    pub id: String,
    pub label: String,
    pub version: String,
    pub font: CellFont,
    /// A style for every role.
    pub roles: BTreeMap<Role, CellStyle>,
    /// On top of `check` when the check does not hold.
    pub failed_check: CellStyle,
    /// Excel codes by name: the built-in ones, with the kit's over them.
    pub formats: BTreeMap<String, String>,
    pub charts: ChartStyle,
    /// How serious each audit rule is. Every known rule is here.
    pub rules: BTreeMap<String, Severity>,
    /// An `.xlsx` whose theme exports start from, relative to the add-on's folder.
    pub template: Option<String>,
    /// The checklist for the model-auditor agent, relative to the add-on's folder. `None` means the
    /// neutral one, [`neutral_reviewer`].
    pub reviewer: Option<String>,
    /// Roles whose style was worked out from the kit's colours, because the kit has no style for them.
    pub derived: Vec<Role>,
    /// What to tell the person about the kit, as sentences.
    pub notes: Vec<String>,
    colors: Colors,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Colors {
    #[serde(serialize_with = "hex", deserialize_with = "unhex")]
    light: BTreeMap<String, Rgb>,
    #[serde(serialize_with = "hex", deserialize_with = "unhex")]
    dark: BTreeMap<String, Rgb>,
}

fn hex<S: serde::Serializer>(colors: &BTreeMap<String, Rgb>, to: S) -> Result<S::Ok, S::Error> {
    to.collect_map(colors.iter().map(|(name, rgb)| (name, rgb.to_string())))
}

fn unhex<'de, D: serde::Deserializer<'de>>(from: D) -> Result<BTreeMap<String, Rgb>, D::Error> {
    let colors = BTreeMap::<String, String>::deserialize(from)?;
    let read = |(name, text): (String, String)| match text.parse() {
        Ok(rgb) => Ok((name, rgb)),
        Err(()) => Err(serde::de::Error::custom(format!("`{text}` is not a color"))),
    };
    colors.into_iter().map(read).collect()
}

/// The colours of one theme by token name. Groups join with hyphens, as in the page's variables.
fn read_theme(
    neutral: &str,
    kit: &Value,
    theme: &str,
    notes: &mut Vec<String>,
) -> BTreeMap<String, Rgb> {
    fn flatten<'a>(group: &'a Value, prefix: &str, out: &mut Vec<(String, &'a Value)>) {
        for (key, node) in group.as_object().into_iter().flatten() {
            let name = if prefix.is_empty() { key.clone() } else { format!("{prefix}-{key}") };
            if key.starts_with('$') {
                continue;
            }
            match node.get("$value") {
                Some(value) => out.push((name, value)),
                None => flatten(node, &name, out),
            }
        }
    }
    let neutral: Value = serde_json::from_str(neutral).expect("the neutral tokens are valid JSON");
    let mut tokens = Vec::new();
    flatten(&neutral["color"], "", &mut tokens);
    flatten(&kit["color"], "", &mut tokens);

    // The page's own colour first: translucent colours are laid over it.
    let white = Rgb(255, 255, 255);
    let read = |value: &Value, under: Rgb| value.as_str().and_then(|value| parse(value, under));
    let surfaces = tokens.iter().rev().filter(|(name, _)| name == "surface");
    let page = surfaces.filter_map(|(_, value)| read(value, white)).next().unwrap_or(white);

    let mut colors = BTreeMap::new();
    for (name, value) in tokens {
        match read(value, page) {
            Some(rgb) => drop(colors.insert(name, rgb)),
            None => notes
                .push(format!("The {theme} color {name} is not hex or rgb(), so it is left out.")),
        }
    }
    colors.insert("surface".into(), page);
    colors
}

impl Colors {
    /// The neutral colours with the kit's over them. A value that is not a colour is reported and
    /// the neutral one stays. Afterwards both themes have the same names, and text reads on the page.
    fn read(light: &Value, dark: &Value, notes: &mut Vec<String>) -> Self {
        let mut colors = Self {
            light: read_theme(NEUTRAL_LIGHT, light, "light", notes),
            dark: read_theme(NEUTRAL_DARK, dark, "dark", notes),
        };
        let mut fill_in = |from: &BTreeMap<String, Rgb>, to: &mut BTreeMap<String, Rgb>, theme| {
            for (name, rgb) in from {
                if !to.contains_key(name) {
                    notes.push(format!(
                        "The {theme} theme has no color {name}, so the one from the other theme is used."
                    ));
                    to.insert(name.clone(), *rgb);
                }
            }
        };
        fill_in(&colors.light, &mut colors.dark, "dark");
        fill_in(&colors.dark, &mut colors.light, "light");
        for (theme, colors) in [("light", &mut colors.light), ("dark", &mut colors.dark)] {
            let (text, page) = (colors["text"], colors["surface"]);
            if contrast(text, page) < TEXT_CONTRAST {
                let (black, white) = (Rgb(0, 0, 0), Rgb(255, 255, 255));
                let best =
                    if contrast(black, page) > contrast(white, page) { black } else { white };
                colors.insert("text".into(), best);
                notes.push(format!(
                    "In the {theme} theme, text does not read on surface, so cells use {best} for text."
                ));
            }
        }
        colors
    }

    fn of(&self, theme: Theme) -> &BTreeMap<String, Rgb> {
        match theme {
            Theme::Light => &self.light,
            Theme::Dark => &self.dark,
        }
    }

    fn get(&self, theme: Theme, color: &Color) -> Option<Rgb> {
        match color {
            Color::Fixed(rgb) => Some(*rgb),
            Color::Token(name) => self.of(theme).get(name).copied(),
        }
    }

    /// Whether `text` reads on `fill` (or on the page) in both themes.
    fn reads_on(&self, text: &Color, fill: Option<&Color>) -> bool {
        let page = Color::token("surface");
        Theme::ALL.into_iter().all(|theme| {
            match (self.get(theme, text), self.get(theme, fill.unwrap_or(&page))) {
                (Some(text), Some(fill)) => contrast(text, fill) >= TEXT_CONTRAST,
                _ => false,
            }
        })
    }

    /// Whether two colours look different in both themes.
    fn told_apart(&self, a: &Color, b: &Color) -> bool {
        Theme::ALL.into_iter().all(|theme| match (self.get(theme, a), self.get(theme, b)) {
            (Some(a), Some(b)) => difference(a, b) >= TOLD_APART,
            _ => false,
        })
    }
}

/// A style for each role, from those the kit gives (`given`) and its colours. The neutral kit's
/// styles are the pattern: blue for what a person types, plain text for formulas, green for what
/// comes from elsewhere. A kit's own accent takes the place of the blue. Where a colour would be
/// hard to read, or would make inputs, formulas and links look alike, the next one is tried.
fn derive(
    colors: &Colors,
    pattern: &BTreeMap<Role, CellStyle>,
    given: BTreeMap<Role, CellStyle>,
) -> BTreeMap<Role, CellStyle> {
    let text = Color::token("text");
    let choose = |fill: Option<&Color>, apart_from: &[&Color], names: &[&str]| {
        names.iter().map(|name| Color::token(name)).find(|color| {
            colors.reads_on(color, fill) && apart_from.iter().all(|c| colors.told_apart(color, c))
        })
    };
    let color_of = |role: Role| -> Option<Color> {
        given.get(&role).map(|style| style.color.clone().unwrap_or_else(|| text.clone()))
    };
    let inputs = ["accent", "chart-1", "chart-2", "chart-3", "callout-note", "chart-4"];
    let links = ["success", "chart-3", "callout-tip", "chart-2", "chart-4", "callout-important"];
    let calc = color_of(Role::Calc).unwrap_or_else(|| text.clone());

    let mut roles = pattern.clone();
    let mut input_color = color_of(Role::Input);
    if input_color.is_none() {
        let link = color_of(Role::Link);
        let apart: Vec<&Color> = [Some(&calc), link.as_ref()].into_iter().flatten().collect();
        let input = roles.entry(Role::Input).or_default();
        let mut color = choose(input.fill.as_ref(), &apart, &inputs);
        if color.is_none() {
            input.fill = None;
            color = choose(None, &apart, &inputs);
        }
        // With no colour that works, an input is underlined: it must look like one in every kit.
        if color.is_none() {
            input.underline = Some(true);
        }
        input.color = Some(color.unwrap_or_else(|| text.clone()));
        input_color = input.color.clone();
    }
    let input_color = input_color.unwrap_or_else(|| text.clone());

    let link = roles.entry(Role::Link).or_default();
    match choose(link.fill.as_ref(), &[&calc, &input_color], &links) {
        Some(color) => link.color = Some(color),
        None => {
            link.color = Some(text.clone());
            link.italic = Some(true);
        }
    }
    for style in roles.values_mut() {
        make_readable(style, colors);
    }
    roles.extend(given);
    roles
}

/// Falls back to the text colour, and then to no fill, when a style's text does not read.
fn make_readable(style: &mut CellStyle, colors: &Colors) {
    let text = Color::token("text");
    if !colors.reads_on(style.color.as_ref().unwrap_or(&text), style.fill.as_ref()) {
        if !colors.reads_on(&text, style.fill.as_ref()) {
            style.fill = None;
        }
        style.color = Some(text);
    }
}

/// Drops the colours of a style that name no token, so a wrong name shows as the default colour.
fn keep_known_colors(style: &mut CellStyle, field: &str, colors: &Colors, notes: &mut Vec<String>) {
    let mut check = |color: &mut Option<Color>, part: &str| {
        if color.as_ref().is_some_and(|c| colors.get(Theme::Light, c).is_none()) {
            let name = color.take().unwrap_or_else(|| Color::token("text"));
            notes.push(format!(
                "sheet.json: {field}.{part} names the color {name}, which no token has."
            ));
        }
    };
    check(&mut style.color, "color");
    check(&mut style.fill, "fill");
    if let Some(border) = &mut style.border {
        let sides: [&mut Option<Edge>; 4] =
            [&mut border.top, &mut border.right, &mut border.bottom, &mut border.left];
        for edge in sides.into_iter().flatten() {
            check(&mut edge.color, "border");
        }
    }
}

/// The chart style with a kit's fields over `base`, each checked on its own.
fn charts(
    base: ChartStyle,
    fields: Map<String, Value>,
    colors: &Colors,
    notes: &mut Vec<String>,
) -> ChartStyle {
    let mut style = base;
    let known = |color: &Color| colors.get(Theme::Light, color).is_some();
    let color = |value: &Value| serde_json::from_value(value.clone()).ok().filter(known);
    let number =
        |value: &Value, low: f64, high: f64| value.as_f64().filter(|n| (low..=high).contains(n));
    let whole = |value: &Value, low: u16, high: u16| {
        value.as_u64().and_then(|n| u16::try_from(n).ok()).filter(|n| (low..=high).contains(n))
    };
    for (key, value) in fields {
        let ok = match key.as_str() {
            "palette" => value
                .as_array()
                .and_then(|list| list.iter().map(color).collect::<Option<Vec<_>>>())
                .filter(|list| !list.is_empty())
                .map(|list| style.palette = list),
            "highlight" => color(&value).map(|c| style.highlight = c),
            "muted" => color(&value).map(|c| style.muted = c),
            "text" => color(&value).map(|c| style.text = c),
            "axis" => color(&value).map(|c| style.axis = c),
            "gridlines" if value == Value::Bool(false) => {
                style.gridlines = None;
                Some(())
            }
            "gridlines" => color(&value).map(|c| style.gridlines = Some(c)),
            "title" => value.as_object().map(|fields| {
                for (key, value) in fields {
                    let ok = match key.as_str() {
                        "bold" => value.as_bool().map(|bold| style.title.bold = bold),
                        "size" => size(value).map(|size| style.title.size = size),
                        "color" => color(value).map(|color| style.title.color = color),
                        _ => None,
                    };
                    if ok.is_none() {
                        notes.push(format!("sheet.json: charts.title.{key} cannot be used."));
                    }
                }
            }),
            "size" => size(&value).map(|n| style.size = n),
            "lineWidth" => number(&value, 0.25, 20.0).map(|n| style.line_width = n),
            "gap" => whole(&value, 0, 500).map(|n| style.gap = n),
            "legend" => serde_json::from_value(value).ok().map(|legend| style.legend = legend),
            "maxSeries" => whole(&value, 1, 255).map(|n| style.max_series = n),
            _ => {
                notes.push(format!("sheet.json: charts.{key} is not a field this canvas knows."));
                continue;
            }
        };
        if ok.is_none() {
            notes.push(format!("sheet.json: charts.{key} has a value that cannot be used."));
        }
    }
    style
}

fn plain_charts() -> ChartStyle {
    let token = Color::token;
    ChartStyle {
        palette: (1..=6).map(|n| token(&format!("chart-{n}"))).collect(),
        highlight: token("accent"),
        muted: token("border-strong"),
        text: token("text-muted"),
        title: TitleStyle { bold: true, size: 12.0, color: token("text") },
        axis: token("border-strong"),
        gridlines: Some(token("border")),
        size: 9.0,
        line_width: 2.0,
        gap: 60,
        legend: Legend::Bottom,
        max_series: 6,
    }
}

/// The reviewer checklist of the neutral kit, for a kit without its own.
pub fn neutral_reviewer() -> &'static str {
    NEUTRAL_REVIEWER
}

impl SheetKit {
    /// The kit that ships with sheet-canvas.
    pub fn neutral() -> Self {
        let kit: Value = serde_json::from_str(NEUTRAL_KIT).expect("the neutral kit is valid JSON");
        let text = |key: &str| kit[key].as_str().unwrap_or_default();
        Self::load(&KitSource {
            id: text("id"),
            label: text("label"),
            version: text("version"),
            light: &Value::Null,
            dark: &Value::Null,
            sans: None,
            addon: Some(NEUTRAL_ADDON),
        })
    }

    /// A kit made whole. Never fails: what is missing or wrong is derived from the kit's colours
    /// or taken from the neutral kit, and `notes` says so.
    pub fn load(source: &KitSource<'_>) -> Self {
        let mut notes = Vec::new();
        let colors = Colors::read(source.light, source.dark, &mut notes);
        let neutral =
            Addon::read(NEUTRAL_ADDON, &mut Vec::new()).expect("the neutral add-on reads");
        let addon = source.addon.and_then(|json| Addon::read(json, &mut notes));
        if source.addon.is_none() {
            notes.push(format!(
                "{} has no styles for sheets, so they are worked out from its colors.",
                source.label
            ));
        }
        let addon = addon.unwrap_or_default();

        let mut given = addon.roles;
        for (role, style) in &mut given {
            keep_known_colors(style, &format!("roles.{role}"), &colors, &mut notes);
            let text = style.color.clone().unwrap_or_else(|| Color::token("text"));
            if !colors.reads_on(&text, style.fill.as_ref()) {
                notes.push(format!(
                    "The {role} style is hard to read: its text needs a contrast of {TEXT_CONTRAST}:1 in light and dark."
                ));
            }
        }
        let derived = Role::ALL.into_iter().filter(|role| !given.contains_key(role)).collect();
        let roles = derive(&colors, &neutral.roles, given);

        let check = &roles[&Role::Check];
        let failed_check = match addon.failed_check {
            Some(mut style) => {
                keep_known_colors(&mut style, "failedCheck", &colors, &mut notes);
                let shown = check.with(&style);
                let text = shown.color.unwrap_or_else(|| Color::token("text"));
                if !colors.reads_on(&text, shown.fill.as_ref()) {
                    notes.push(format!(
                        "A failed check is hard to read: its text needs a contrast of {TEXT_CONTRAST}:1 in light and dark."
                    ));
                }
                style
            }
            None => {
                let mut style = neutral.failed_check.unwrap_or_default();
                if !colors.reads_on(&Color::token("danger"), check.fill.as_ref()) {
                    // The page's colour as a fill hides the check's own.
                    style.fill = Some(Color::token("surface"));
                    make_readable(&mut style, &colors);
                }
                style
            }
        };

        let mut formats: BTreeMap<String, String> =
            BUILTIN_FORMATS.map(|(name, code)| (name.to_string(), code.to_string())).into();
        formats.extend(addon.formats);
        let mut rules = neutral.rules;
        rules.extend(addon.rules);
        debug_assert!(RULES.iter().all(|rule| rules.contains_key(*rule)));

        let family = addon.font.family.or_else(|| {
            source.sans.map(str::trim).filter(|name| !name.is_empty()).map(str::to_string)
        });
        let font = CellFont {
            // A kit's own family without files has none to draw pictures with.
            files: family.is_some().then(|| addon.font.files.unwrap_or_default()),
            family: family.or(neutral.font.family).unwrap_or_default(),
            excel: addon.font.excel.or(neutral.font.excel).unwrap_or_default(),
            size: addon.font.size.or(neutral.font.size).unwrap_or(10.0),
        };
        Self {
            id: source.id.into(),
            label: source.label.into(),
            version: source.version.into(),
            font,
            roles,
            failed_check,
            formats,
            charts: charts(plain_charts(), addon.charts, &colors, &mut notes),
            rules,
            template: addon.template,
            reviewer: addon.reviewer,
            derived,
            notes,
            colors,
        }
    }

    /// The value of a colour in a theme. `None` is a token name the kit does not have, which a
    /// workbook's own styles can hold.
    pub fn color(&self, theme: Theme, color: &Color) -> Option<Rgb> {
        self.colors.get(theme, color)
    }

    /// Every colour of a theme, by token name.
    pub fn colors(&self, theme: Theme) -> &BTreeMap<String, Rgb> {
        self.colors.of(theme)
    }

    pub fn role(&self, role: Role) -> &CellStyle {
        &self.roles[&role]
    }

    /// The colours for an exported workbook's theme, so Excel's colour picker offers the kit's.
    pub fn excel_theme(&self) -> ExcelTheme {
        let color = |name: &str| self.colors.light.get(name).copied().unwrap_or(Rgb(0, 0, 0));
        let mut accents: Vec<Rgb> =
            self.charts.palette.iter().filter_map(|c| self.color(Theme::Light, c)).collect();
        // A short palette is filled up, first with colours that are not in it yet.
        let more: Vec<Rgb> = (1..=6).map(|i| color(&format!("chart-{i}"))).collect();
        let unused: Vec<Rgb> = more.iter().filter(|c| !accents.contains(c)).copied().collect();
        accents.extend(unused.into_iter().chain(more));
        ExcelTheme {
            dark1: color("text"),
            light1: color("surface"),
            dark2: color("text-muted"),
            light2: color("surface-sunken"),
            accents: std::array::from_fn(|i| accents[i]),
            link: color("accent"),
            followed_link: color("text-muted"),
        }
    }
}
