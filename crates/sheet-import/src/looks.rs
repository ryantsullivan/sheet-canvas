//! How cells look: the file's fonts, fills, borders and number formats, as roles of the brand kit where
//! they are the same and as direct formatting where they are not.

use std::collections::HashMap;

use sheet_kit::{SheetKit, Theme};
use sheet_model::cells::{CellLine, Content};
use sheet_model::files::Styles;
use sheet_model::numfmt::{NumberFormat, plain_code};
use sheet_model::style::{Align, Border, Edge, Hue, Line, Rgb, Vertical};
use sheet_model::{BUILTIN_FORMATS, CellStyle, Color, Mark, Role, Run, Words, link};

use crate::xml::Node;

/// The colours Excel falls back on when a file has no theme: light 1, dark 1, light 2, dark 2, the
/// accents, links.
const OFFICE: [u32; 12] = [
    0xFFFFFF, 0x000000, 0xEEECE1, 0x1F497D, 0x4F81BD, 0xC0504D, 0x9BBB59, 0x8064A2, 0x4BACC6,
    0xF79646, 0x0000FF, 0x800080,
];

/// Excel's palette of numbered colours, from 8 on. The first eight are the same again.
const PALETTE: [u32; 56] = [
    0x000000, 0xFFFFFF, 0xFF0000, 0x00FF00, 0x0000FF, 0xFFFF00, 0xFF00FF, 0x00FFFF, 0x800000,
    0x008000, 0x000080, 0x808000, 0x800080, 0x008080, 0xC0C0C0, 0x808080, 0x9999FF, 0x993366,
    0xFFFFCC, 0xCCFFFF, 0x660066, 0xFF8080, 0x0066CC, 0xCCCCFF, 0x000080, 0xFF00FF, 0xFFFF00,
    0x00FFFF, 0x800080, 0x800000, 0x008080, 0x0000FF, 0x00CCFF, 0xCCFFFF, 0xCCFFCC, 0xFFFF99,
    0x99CCFF, 0xFF99CC, 0xCC99FF, 0xFFCC99, 0x3366FF, 0x33CCCC, 0x99CC00, 0xFFCC00, 0xFF9900,
    0xFF6600, 0x666699, 0x969696, 0x003366, 0x339966, 0x003300, 0x333300, 0x993300, 0x993366,
    0x333399, 0x333333,
];

/// The code of a number format that a file names by its number alone.
fn built_in(id: u32) -> Option<&'static str> {
    Some(match id {
        0 => "General",
        1 => "0",
        2 => "0.00",
        3 => "#,##0",
        4 => "#,##0.00",
        5 => "$#,##0_);($#,##0)",
        6 => "$#,##0_);[Red]($#,##0)",
        7 => "$#,##0.00_);($#,##0.00)",
        8 => "$#,##0.00_);[Red]($#,##0.00)",
        9 => "0%",
        10 => "0.00%",
        11 => "0.00E+00",
        12 => "# ?/?",
        13 => "# ??/??",
        14 => "m/d/yyyy",
        15 => "d-mmm-yy",
        16 => "d-mmm",
        17 => "mmm-yy",
        18 => "h:mm AM/PM",
        19 => "h:mm:ss AM/PM",
        20 => "h:mm",
        21 => "h:mm:ss",
        22 => "m/d/yyyy h:mm",
        37 => "#,##0_);(#,##0)",
        38 => "#,##0_);[Red](#,##0)",
        39 => "#,##0.00_);(#,##0.00)",
        40 => "#,##0.00_);[Red](#,##0.00)",
        41 => r#"_(* #,##0_);_(* \(#,##0\);_(* "-"_);_(@_)"#,
        42 => r#"_($* #,##0_);_($* \(#,##0\);_($* "-"_);_(@_)"#,
        43 => r#"_(* #,##0.00_);_(* \(#,##0.00\);_(* "-"??_);_(@_)"#,
        44 => r#"_($* #,##0.00_);_($* \(#,##0.00\);_($* "-"??_);_(@_)"#,
        45 => "mm:ss",
        46 => "[h]:mm:ss",
        47 => "mm:ss.0",
        48 => "##0.0E+0",
        49 => "@",
        _ => return None,
    })
}

/// One way that cells look in the file.
#[derive(Clone, Debug, Default)]
pub struct Look {
    pub code: String,
    /// Whether numbers in it show the day, month or year of a date.
    pub is_day: bool,
    /// Whether it draws TRUE and FALSE as a box to tick.
    pub is_box: bool,
    style: CellStyle,
    /// What the named style it stands on means, and how that style looks by itself.
    named: Option<(Role, CellStyle)>,
}

/// What the file has that a workbook cannot show, each counted once a cell uses it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Odd {
    pub turned: bool,
    pub other_font: bool,
}

/// The font of some words of a cell.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Font {
    style: CellStyle,
    family: Option<String>,
    /// Above or below the line, which a workbook does not have.
    is_raised: bool,
}

impl Font {
    pub fn read(node: &Node, colors: &Colors) -> Self {
        let mut style = CellStyle::default();
        font(&mut style, node, None, colors);
        without_black(&mut style);
        let family = node.val("rFont").map(str::to_string);
        let is_raised = node.val("vertAlign").is_some_and(|at| at != "baseline");
        Self { style, family, is_raised }
    }
}

pub struct Looks<'a> {
    kit: &'a SheetKit,
    colors: Colors,
    looks: Vec<Look>,
    pub odd: Vec<Odd>,
    /// The looks that conditional formats give.
    rules: Vec<CellStyle>,
    pub styles: Styles,
    /// Names given so far, by format code and by the text of a style.
    formats: HashMap<String, String>,
    named: HashMap<String, String>,
    /// Numbers in blue and links in green that became inputs and links of the kit.
    pub by_color: usize,
    /// The font of cells that name no other, and its size.
    pub family: Option<String>,
    size: Option<f64>,
}

/// Turns what a file says of a colour into the colour.
#[derive(Clone, Debug)]
pub struct Colors {
    theme: Vec<u32>,
    palette: Vec<u32>,
    /// Kit tokens by the colour they have on light paper.
    tokens: HashMap<Rgb, String>,
}

impl Colors {
    pub fn new(theme: Option<&Node>, styles: Option<&Node>, kit: &SheetKit) -> Self {
        let scheme = theme.and_then(|theme| theme.find("clrScheme"));
        // A theme lists the dark colour of each pair first, and cells count the light one first.
        let order = [1, 0, 3, 2, 4, 5, 6, 7, 8, 9, 10, 11];
        let own: Option<Vec<u32>> = scheme.map(|scheme| {
            let color = |at: usize| {
                let node = scheme.children.get(at)?.children.first()?;
                hex(node.attr("lastClr").or_else(|| node.attr("val"))?)
            };
            order.iter().enumerate().map(|(i, at)| color(*at).unwrap_or(OFFICE[i])).collect()
        });
        let listed = styles.and_then(|styles| styles.at(&["colors", "indexedColors"]));
        let palette = match listed {
            Some(list) => {
                let own = list.children.iter().map(|c| c.attr("rgb").and_then(hex).unwrap_or(0));
                own.skip(8).collect()
            }
            None => PALETTE.to_vec(),
        };
        let mut tokens: HashMap<Rgb, String> = HashMap::new();
        for (name, color) in kit.colors(Theme::Light) {
            // Of tokens with one colour, those that the kit's roles are made of come first, then the
            // plainest.
            let rank = |name: &str| {
                let is_of = |own: &Option<Color>| own.as_ref() == Some(&Color::token(name));
                let in_role = |role: Role| {
                    let style = kit.role(role);
                    is_of(&style.color) || is_of(&style.fill)
                };
                (!Role::ALL.into_iter().any(in_role), name.split('-').count(), name.len())
            };
            let is_better = tokens.get(color).is_none_or(|own| rank(name) < rank(own));
            if is_better {
                tokens.insert(*color, name.clone());
            }
        }
        Self { theme: own.unwrap_or_else(|| OFFICE.to_vec()), palette, tokens }
    }

    /// The colour of an element such as `<color theme="4" tint="0.4"/>`, or none for an automatic one.
    fn cell(&self, node: &Node) -> Option<Rgb> {
        let base = if let Some(at) = node.whole("theme") {
            *self.theme.get(at as usize)?
        } else if let Some(text) = node.attr("rgb") {
            hex(text)?
        } else {
            let at = node.whole("indexed")? as usize;
            *self.palette.get(if at < 8 { at } else { at - 8 })?
        };
        Some(tinted(rgb(base), node.number("tint").unwrap_or(0.0)))
    }

    /// The colour as the workbook writes it: the kit's own name for it, when it has one.
    pub fn named(&self, color: Rgb) -> Color {
        match self.tokens.get(&color) {
            Some(name) => Color::Token(name.clone()),
            None => Color::Fixed(color),
        }
    }

    /// A colour of the kit as cells have it in a file, so that two can be compared.
    pub fn same(&self, color: &Color, kit: &SheetKit) -> Color {
        kit.color(Theme::Light, color).map_or_else(|| color.clone(), |color| self.named(color))
    }

    /// One of the theme's six accents, counted from 1.
    pub fn accent(&self, n: usize) -> Option<Color> {
        self.theme.get(n + 3).filter(|_| n > 0).map(|color| self.named(rgb(*color)))
    }

    pub fn color(&self, node: &Node) -> Option<Color> {
        self.cell(node).map(|color| self.named(color))
    }

    /// A colour in a drawing: `<a:schemeClr val="accent1"><a:lumMod val="75000"/></a:schemeClr>`.
    pub fn drawn(&self, node: &Node) -> Option<Color> {
        let own = node.children.first()?;
        let base = match own.name.as_str() {
            "srgbClr" => hex(own.attr("val")?)?,
            "sysClr" => hex(own.attr("lastClr")?)?,
            "schemeClr" => {
                let at = match own.attr("val")? {
                    "bg1" | "lt1" => 0,
                    "tx1" | "dk1" => 1,
                    "bg2" | "lt2" => 2,
                    "tx2" | "dk2" => 3,
                    "hlink" => 10,
                    "folHlink" => 11,
                    name => 3 + name.strip_prefix("accent")?.parse::<usize>().ok()?,
                };
                *self.theme.get(at)?
            }
            _ => return None,
        };
        let share = |name: &str| {
            let n: f64 = own.val(name)?.parse().ok()?;
            Some(n / 100_000.0)
        };
        let (h, mut l, s) = hls(rgb(base));
        l = l * share("lumMod").unwrap_or(1.0) + share("lumOff").unwrap_or(0.0);
        Some(self.named(from_hls(h, l.clamp(0.0, 1.0), s)))
    }
}

/// Reads `FF1F4E79` or `1F4E79`.
fn hex(text: &str) -> Option<u32> {
    let text = text.trim_start_matches('#');
    let is_hex = matches!(text.len(), 6 | 8) && text.bytes().all(|b| b.is_ascii_hexdigit());
    is_hex.then(|| u32::from_str_radix(&text[text.len() - 6..], 16).ok())?
}

fn rgb(n: u32) -> Rgb {
    let [_, r, g, b] = n.to_be_bytes();
    Rgb(r, g, b)
}

/// A colour made lighter by a tint above zero, or darker by one below, as Excel does.
fn tinted(color: Rgb, tint: f64) -> Rgb {
    if tint == 0.0 {
        return color;
    }
    let (h, l, s) = hls(color);
    let l = if tint < 0.0 { l * (1.0 + tint) } else { l * (1.0 - tint) + tint };
    from_hls(h, l.clamp(0.0, 1.0), s)
}

/// Hue, lightness and saturation, each from 0 to 1.
fn hls(Rgb(r, g, b): Rgb) -> (f64, f64, f64) {
    let [r, g, b] = [r, g, b].map(|n| f64::from(n) / 255.0);
    let (high, low) = (r.max(g).max(b), r.min(g).min(b));
    let (l, range) = ((high + low) / 2.0, high - low);
    if range == 0.0 {
        return (0.0, l, 0.0);
    }
    let s = if l <= 0.5 { range / (high + low) } else { range / (2.0 - high - low) };
    let h = if high == r {
        (g - b) / range
    } else if high == g {
        2.0 + (b - r) / range
    } else {
        4.0 + (r - g) / range
    };
    ((h / 6.0).rem_euclid(1.0), l, s)
}

fn from_hls(h: f64, l: f64, s: f64) -> Rgb {
    let high = if l <= 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let low = 2.0 * l - high;
    let part = |h: f64| {
        let h = h.rem_euclid(1.0);
        let n = if h < 1.0 / 6.0 {
            low + (high - low) * h * 6.0
        } else if h < 0.5 {
            high
        } else if h < 2.0 / 3.0 {
            low + (high - low) * (2.0 / 3.0 - h) * 6.0
        } else {
            low
        };
        (n * 255.0).round() as u8
    };
    Rgb(part(h + 1.0 / 3.0), part(h), part(h - 1.0 / 3.0))
}

/// Whether a colour is a blue that people type inputs in.
fn is_blue(color: &Color) -> bool {
    let Color::Fixed(color) = color else { return false };
    let (h, l, s) = hls(*color);
    (200.0..=250.0).contains(&(h * 360.0)) && s > 0.7 && (0.2..=0.65).contains(&l)
}

/// Whether a colour is a green that people write links to other sheets in.
fn is_green(color: &Color) -> bool {
    let Color::Fixed(color) = color else { return false };
    let (h, l, s) = hls(*color);
    (100.0..=160.0).contains(&(h * 360.0)) && s > 0.5 && (0.1..=0.5).contains(&l)
}

/// Whether numbers in a format show a day, a month or a year, and not only a time.
fn shows_day(code: &str) -> bool {
    let mut plain = String::new();
    let mut chars = code.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => _ = chars.by_ref().find(|c| *c == '"'),
            '\\' | '_' | '*' => _ = chars.next(),
            // `[h]` counts all hours. Other brackets hold a colour, a place or a condition.
            '[' => {
                let own: String = chars.by_ref().take_while(|c| *c != ']').collect();
                let own = own.to_ascii_lowercase();
                let is_time =
                    own.starts_with(['h', 'm', 's']) && own.bytes().all(|b| b == own.as_bytes()[0]);
                plain.push_str(if is_time { "h" } else { "" });
            }
            ';' => break,
            c => plain.push(c.to_ascii_lowercase()),
        }
    }
    // `m` on its own is a month unless hours or seconds stand beside it.
    plain.contains(['d', 'y'])
        || plain.contains("mmm")
        || plain.contains('m') && !plain.contains(['h', 's'])
}

/// Where a cell stands.
#[derive(Clone, Copy, Debug, Default)]
pub struct Stand {
    /// A formula elsewhere fills it.
    pub is_filled: bool,
    /// It is in a table, under the headers.
    pub in_list: bool,
}

/// The roles that a formula can have, those that say more first.
const CALCULATED: &[Role] =
    &[Role::Output, Role::Total, Role::Link, Role::Check, Role::Header, Role::Calc];

struct Fonts<'a> {
    all: Vec<&'a Node>,
    size: Option<f64>,
    family: Option<&'a str>,
}

fn list<'a>(styles: Option<&'a Node>, name: &str, item: &'a str) -> Vec<&'a Node> {
    let found = styles.and_then(|styles| styles.child(name));
    found.map(|list| list.all(item).collect()).unwrap_or_default()
}

/// Whether a switch such as `<b/>` or `<b val="0"/>` is on.
fn is_set(node: &Node, name: &str) -> bool {
    node.child(name).is_some_and(|own| own.flag("val") != Some(false))
}

fn font(style: &mut CellStyle, node: &Node, size: Option<f64>, colors: &Colors) {
    let on = |is: bool| is.then_some(true);
    style.bold = on(is_set(node, "b"));
    style.italic = on(is_set(node, "i"));
    style.strike = on(is_set(node, "strike"));
    style.underline = on(node.child("u").is_some_and(|u| u.attr("val") != Some("none")));
    let own = node.child("sz").and_then(|sz| sz.number("val"));
    style.size = own.filter(|own| Some(*own) != size && *own > 0.0 && *own <= 409.0);
    style.color = node.child("color").and_then(|color| colors.color(color));
}

/// Takes out the text's own colour, which follows the theme of the page. A rule keeps it, since the
/// cells under it can have another.
fn without_black(style: &mut CellStyle) {
    let is_black =
        |color: &Color| *color == Color::token("text") || *color == Color::Fixed(Rgb(0, 0, 0));
    style.color = style.color.take().filter(|color| !is_black(color));
}

/// The colour of a fill. In a rule, `is_rule`, the places of the two colours of a pattern are swapped.
fn fill(style: &mut CellStyle, node: &Node, colors: &Colors, is_rule: bool) {
    let color = match node.child("patternFill") {
        Some(own) => {
            let (back, front) = (own.child("bgColor"), own.child("fgColor"));
            match own.attr("patternType") {
                Some("none" | "gray125") => None,
                Some("solid") if !is_rule => front.or(back),
                _ => back.or(front),
            }
        }
        None => node.at(&["gradientFill", "stop", "color"]),
    };
    style.fill = color.and_then(|color| colors.color(color));
}

fn border(style: &mut CellStyle, node: &Node, colors: &Colors) {
    let edge = |names: [&str; 2]| {
        let side = names.iter().find_map(|name| node.child(name))?;
        let line = match side.attr("style")? {
            "none" => return None,
            "medium" | "mediumDashed" | "mediumDashDot" | "mediumDashDotDot" | "slantDashDot" => {
                Line::Medium
            }
            "thick" => Line::Thick,
            "double" => Line::Double,
            "dashed" | "dashDot" | "dashDotDot" => Line::Dashed,
            "dotted" | "hair" => Line::Dotted,
            _ => Line::Thin,
        };
        let color = side.child("color").and_then(|color| colors.color(color));
        let color =
            color.filter(|c| *c != Color::token("text") && *c != Color::Fixed(Rgb(0, 0, 0)));
        Some(Edge { line, color, other: Default::default() })
    };
    let border = Border {
        top: edge(["top", "top"]),
        right: edge(["right", "end"]),
        bottom: edge(["bottom", "bottom"]),
        left: edge(["left", "start"]),
        other: Default::default(),
    };
    style.border = (border != Border::default()).then_some(border);
}

fn alignment(style: &mut CellStyle, node: &Node) {
    style.align = match node.attr("horizontal") {
        Some("left") => Some(Align::Left),
        Some("center" | "centerContinuous") => Some(Align::Center),
        Some("right") => Some(Align::Right),
        Some("fill") => Some(Align::Fill),
        Some("justify" | "distributed") => Some(Align::Justify),
        _ => None,
    };
    style.vertical = match node.attr("vertical") {
        Some("top") => Some(Vertical::Top),
        Some("center" | "justify" | "distributed") => Some(Vertical::Middle),
        _ => None,
    };
    style.wrap = node.is_on("wrapText").then_some(true);
    let indent = node.whole("indent").filter(|n| *n > 0);
    style.indent = indent.map(|n| n.min(15) as u8);
}

/// The look that a conditional format gives.
fn changes(node: &Node, colors: &Colors) -> CellStyle {
    let mut style = CellStyle::default();
    if let Some(own) = node.child("font") {
        font(&mut style, own, None, colors);
        style.size = None;
    }
    if let Some(own) = node.child("fill") {
        fill(&mut style, own, colors, true);
    }
    if let Some(own) = node.child("border") {
        border(&mut style, own, colors);
    }
    style
}

/// What Excel's own named styles are for.
fn meaning(style: &Node) -> Option<Role> {
    match style.whole("builtinId")? {
        20 => Some(Role::Input),
        21 => Some(Role::Output),
        22 => Some(Role::Calc),
        23 => Some(Role::Check),
        24 => Some(Role::Link),
        25 => Some(Role::Total),
        16..=19 => Some(Role::Header),
        _ => None,
    }
}

impl<'a> Looks<'a> {
    pub fn new(styles: Option<&Node>, colors: Colors, kit: &'a SheetKit) -> Self {
        let fonts = list(styles, "fonts", "font");
        let first = fonts.first().copied();
        let fonts = Fonts {
            size: first.and_then(|font| font.child("sz")?.number("val")),
            family: first.and_then(|font| font.val("name")),
            all: fonts,
        };
        let (fills, borders) = (list(styles, "fills", "fill"), list(styles, "borders", "border"));
        let codes: HashMap<u32, &str> = list(styles, "numFmts", "numFmt")
            .into_iter()
            .filter_map(|own| Some((own.whole("numFmtId")?, own.attr("formatCode")?)))
            .collect();
        let read = |xf: &Node| {
            let mut style = CellStyle::default();
            let at = |name: &str| xf.whole(name).map(|n| n as usize);
            let own = at("fontId").and_then(|at| fonts.all.get(at));
            let mut odd = Odd::default();
            if let Some(own) = own {
                font(&mut style, own, fonts.size, &colors);
                without_black(&mut style);
                odd.other_font = own.val("name") != fonts.family;
            }
            if let Some(own) = at("fillId").and_then(|at| fills.get(at)) {
                fill(&mut style, own, &colors, false);
            }
            if let Some(own) = at("borderId").and_then(|at| borders.get(at)) {
                border(&mut style, own, &colors);
            }
            if let Some(own) = xf.child("alignment") {
                alignment(&mut style, own);
                odd.turned = own.whole("textRotation").is_some_and(|by| by != 0);
            }
            (style, odd)
        };
        let bases: Vec<CellStyle> =
            list(styles, "cellStyleXfs", "xf").into_iter().map(|xf| read(xf).0).collect();
        let named: HashMap<u32, Role> = list(styles, "cellStyles", "cellStyle")
            .into_iter()
            .filter_map(|own| Some((own.whole("xfId")?, meaning(own)?)))
            .collect();
        let (mut looks, mut odds) = (Vec::new(), Vec::new());
        for xf in list(styles, "cellXfs", "xf") {
            let (style, odd) = read(xf);
            // The one thing that Excel keeps in this place.
            let is_box = xf.find("xfComplement").is_some();
            let id = xf.whole("numFmtId").unwrap_or(0);
            let code = codes.get(&id).copied().or_else(|| built_in(id)).unwrap_or("General");
            let is_date = NumberFormat::parse(code).is_ok_and(|format| format.is_date());
            let on = xf.whole("xfId").unwrap_or(0);
            let base = bases.get(on as usize).cloned().unwrap_or_default();
            looks.push(Look {
                is_box,
                is_day: is_date && shows_day(code),
                code: code.to_string(),
                style,
                named: named.get(&on).map(|role| (*role, base)),
            });
            odds.push(odd);
        }
        let rules = list(styles, "dxfs", "dxf").into_iter();
        let rules = rules.map(|own| changes(own, &colors)).collect();
        let mut formats = HashMap::new();
        for (name, code) in BUILTIN_FORMATS {
            // `year` and a whole number are both `0`. The plainer name is for the format alone.
            formats.entry(plain_code(code)).or_insert_with(|| name.to_string());
        }
        for (name, code) in &kit.formats {
            formats.entry(plain_code(code)).or_insert_with(|| name.clone());
        }
        Self {
            kit,
            colors,
            looks,
            odd: odds,
            rules,
            styles: Styles::default(),
            formats,
            named: HashMap::new(),
            by_color: 0,
            family: first.and_then(|font| font.val("name")).map(str::to_string),
            size: first.and_then(|font| font.child("sz")?.number("val")),
        }
    }

    pub fn colors(&self) -> &Colors {
        &self.colors
    }

    pub fn kit(&self) -> &'a SheetKit {
        self.kit
    }

    pub fn get(&self, at: u32) -> Option<&Look> {
        self.looks.get(at as usize)
    }

    /// Whether a cell with nothing in it is worth keeping for its look.
    pub fn shows(&self, at: u32) -> bool {
        let look = self.get(at);
        look.is_some_and(|look| look.style != CellStyle::default() || look.code != "General")
    }

    /// Whether cells with nothing in them look different.
    pub fn is_seen(&self, at: u32) -> bool {
        self.get(at).is_some_and(|look| look.style.fill.is_some() || look.style.border.is_some())
    }

    /// Dresses a cell the way the file does.
    pub fn dress(&mut self, line: &mut CellLine, at: u32, stand: Stand) {
        self.dress_as(line, at, stand, None);
    }

    /// The same with another font, as the words of the cell have it.
    pub fn dress_as(
        &mut self,
        line: &mut CellLine,
        at: u32,
        stand: Stand,
        font: Option<&CellStyle>,
    ) {
        let mut look = self.get(at).cloned().unwrap_or_default();
        if let Some(font) = font {
            look.style = font.clone();
        }
        let is_date = matches!(&line.content, Content::Date(date) if !date.has_time());
        let format = self.format(&look.code);
        // A date shows as one without saying so.
        line.format = format.filter(|name| !(is_date && name == "date"));
        let color = look.style.color.clone();
        let (role, mut rest) = self.role(&line.content, look, stand);
        // A role's colour is made for the kit's own fills.
        if matches!(rest.fill, Some(Color::Fixed(_))) {
            rest.color = color;
        }
        line.role = role;
        line.style = self.style(rest);
    }

    /// The text of a cell from its parts, how the cell itself looks, and whether that is all they say.
    /// A cell has the look that all of its words share, since words only add to it.
    pub fn words(&self, at: u32, parts: Vec<(String, Option<Font>)>) -> (Words, CellStyle, bool) {
        let cell = self.get(at).map(|look| look.style.clone()).unwrap_or_default();
        let size = cell.size.or(self.size);
        let own = |font: &Option<Font>| {
            let style = font.as_ref().map_or(&cell, |font| &font.style);
            CellStyle { size: style.size.or(size), ..style.clone() }
        };
        let seen = |text: &str| !text.trim().is_empty();
        let styles: Vec<CellStyle> =
            parts.iter().filter(|(text, _)| seen(text)).map(|(_, font)| own(font)).collect();
        if styles.is_empty() {
            let text: String = parts.into_iter().map(|(text, _)| text).collect();
            return (text.into(), cell, true);
        }
        let all = |on: fn(&CellStyle) -> Option<bool>| {
            styles.iter().all(|style| on(style) == Some(true)).then_some(true)
        };
        let one_size = styles.iter().all(|style| style.size == styles[0].size);
        let color = match styles.iter().any(|style| style.color == cell.color) {
            true => cell.color.clone(),
            false if styles.iter().all(|style| style.color == styles[0].color) => {
                styles[0].color.clone()
            }
            false => None,
        };
        let base = CellStyle {
            bold: all(|style| style.bold),
            italic: all(|style| style.italic),
            underline: all(|style| style.underline),
            strike: all(|style| style.strike),
            size: if one_size {
                styles[0].size.filter(|own| Some(*own) != self.size)
            } else {
                cell.size
            },
            color,
            ..cell.clone()
        };
        let is_whole = one_size
            && parts.iter().filter_map(|(_, font)| font.as_ref()).all(|font| {
                !font.is_raised && (font.family.is_none() || font.family == self.family)
            });
        let is_new = |own: Option<bool>, base: Option<bool>| own == Some(true) && base != own;
        let runs = parts.into_iter().map(|(text, font)| {
            let own = own(&font);
            let color = own.color.clone().unwrap_or_else(|| Color::token("text"));
            let mark = Mark {
                bold: is_new(own.bold, base.bold),
                italic: is_new(own.italic, base.italic),
                underline: is_new(own.underline, base.underline),
                strike: is_new(own.strike, base.strike),
                color: (own.color != base.color).then_some(color),
                link: None,
            };
            Run { text, mark }
        });
        (Words::from_runs(runs), base, is_whole)
    }

    /// Gives the link of a cell to the words of it that look like one, if any do. Excel has one link
    /// for a cell, and shows on its words what it is about.
    pub fn link_words(&self, words: &Words, to: &str) -> Option<Words> {
        let looks_so = |mark: &Mark| mark.underline && mark.color.is_some();
        let mut runs = words.to_runs();
        if !runs.iter().any(|run| looks_so(&run.mark)) {
            return None;
        }
        let usual = link::look().color.map(|color| self.colors.same(&color, self.kit));
        let theme = self.colors.theme.get(10).map(|color| self.colors.named(rgb(*color)));
        for run in runs.iter_mut().filter(|run| looks_so(&run.mark)) {
            run.mark.link = Some(to.to_string());
            run.mark.underline = false;
            let is_usual = run.mark.color == usual || run.mark.color == theme;
            run.mark.color = run.mark.color.take().filter(|_| !is_usual);
        }
        Some(Words::from_runs(runs))
    }

    fn role(&mut self, content: &Content, look: Look, stand: Stand) -> (Option<Role>, CellStyle) {
        let Look { style, named, .. } = look;
        let candidates: &[Role] = match content {
            Content::Formula(_) => CALCULATED,
            _ if stand.is_filled => CALCULATED,
            Content::Text(_) => &[Role::Header, Role::Input, Role::Total, Role::Label],
            Content::Number(_) | Content::Date(_) | Content::Bool(_) => {
                &[Role::Input, Role::Header, Role::Total]
            }
            Content::Blank | Content::Error(_) => &[Role::Input, Role::Header, Role::Total],
        };
        if let Some((role, base)) = named.filter(|(role, _)| candidates.contains(role)) {
            return (Some(role), beyond(&style, &base));
        }
        // In a list, an export gives an input its color and leaves the fill to the shading of the rows.
        let input = CellStyle { fill: None, ..self.plain(self.kit.role(Role::Input)) };
        let is_typed = candidates.contains(&Role::Input) && *content != Content::Blank;
        let is_bare = style.fill.is_none() && style.underline.is_none();
        if stand.in_list
            && is_typed
            && is_bare
            && input.color.is_some()
            && style.with(&input) == style
        {
            return (Some(Role::Input), beyond(&style, &input));
        }
        let mut best: Option<(usize, Role, CellStyle)> = None;
        for role in candidates {
            let own = self.plain(self.kit.role(*role));
            let said = said(&own);
            let is_kept = style.with(&own) == style;
            if is_kept && best.as_ref().is_none_or(|(most, ..)| said > *most) {
                best = Some((said, *role, beyond(&style, &own)));
            }
        }
        // A role that has no look of its own says what the content does, so only these two get it.
        if let Some((said, role, rest)) = best
            && (said > 0 || matches!(role, Role::Label | Role::Calc))
        {
            return (Some(role), rest);
        }
        let by_color = match (&style.color, content) {
            (Some(color), Content::Number(_) | Content::Date(_)) if is_blue(color) => {
                Some(Role::Input)
            }
            (Some(color), Content::Formula(text)) if is_green(color) && text.contains('!') => {
                Some(Role::Link)
            }
            _ => None,
        };
        if by_color.is_some() {
            self.by_color += 1;
            return (by_color, CellStyle { color: None, ..style });
        }
        (None, style)
    }

    /// A look of the kit without what every cell has, and with its colours named as those of the file are.
    fn plain(&self, style: &CellStyle) -> CellStyle {
        let mut style = style.clone();
        let same = |color: Color| self.colors.same(&color, self.kit);
        style.color = style.color.map(same).filter(|color| *color != Color::token("text"));
        style.fill = style.fill.map(same);
        // Cells stand at the bottom by themselves, and a file does not say so.
        style.vertical = style.vertical.filter(|at| *at != Vertical::Bottom);
        if let Some(border) = &mut style.border {
            let sides = [&mut border.top, &mut border.right, &mut border.bottom, &mut border.left];
            for edge in sides.into_iter().flatten() {
                edge.color = edge.color.take().map(same);
            }
        }
        style
    }

    /// The name of a number format, or none for the plain one.
    pub fn format(&mut self, code: &str) -> Option<String> {
        let read = NumberFormat::parse(code).ok()?;
        let plain = plain_code(code);
        if plain == "general" || code.is_empty() {
            return None;
        }
        if let Some(name) = self.formats.get(&plain) {
            return Some(name.clone());
        }
        let base = if read.is_percent() {
            "percent"
        } else if read.is_date() {
            "date"
        } else if code.contains(['$', '€', '£', '¥']) {
            "currency"
        } else {
            "number"
        };
        let is_free = |name: &String| {
            !self.styles.formats.contains_key(name) && !self.kit.formats.contains_key(name)
        };
        let name = (1..).map(|n| format!("{base}-{n}")).find(is_free)?;
        self.styles.formats.insert(name.clone(), code.to_string());
        self.formats.insert(plain, name.clone());
        Some(name)
    }

    /// The name of direct formatting, or none when it says nothing.
    fn style(&mut self, mut style: CellStyle) -> Option<String> {
        if style == CellStyle::default() {
            return None;
        }
        // The kit's colours change with the theme, and text on a fill that does not has to stay too.
        if let Some(Color::Fixed(_)) = style.fill {
            let own = style.color.and_then(|color| self.kit.color(Theme::Light, &color));
            style.color = Some(Color::Fixed(own.unwrap_or(Rgb(0, 0, 0))));
        }
        let text = serde_json::to_string(&style).unwrap_or_default();
        if let Some(name) = self.named.get(&text) {
            return Some(name.clone());
        }
        let base = words(&style);
        let numbered = (2..).map(|n| format!("{base}-{n}"));
        let name = std::iter::once(base.clone())
            .chain(numbered)
            .find(|name| !self.styles.styles.contains_key(name))?;
        self.styles.styles.insert(name.clone(), style);
        self.named.insert(text, name.clone());
        Some(name)
    }

    /// The color of a choice that a conditional format gives and nothing else, if it is one of ours.
    pub fn hue(&self, node: &Node) -> Option<Hue> {
        let style = match node.child("dxf") {
            Some(own) => &changes(own, &self.colors),
            None => self.rules.get(node.whole("dxfId")? as usize)?,
        };
        let surface = self.kit.color(Theme::Light, &Color::token("surface"));
        let surface = surface.unwrap_or(Rgb(255, 255, 255));
        let is_plain =
            CellStyle { fill: None, color: None, ..style.clone() } == CellStyle::default();
        let fill = style.fill.as_ref().filter(|_| is_plain)?;
        Hue::ALL.into_iter().find(|hue| self.colors.named(hue.on(surface)) == *fill)
    }

    /// The name of the style that a conditional format gives. Newer rules have the look inside them.
    pub fn rule(&mut self, node: &Node) -> Option<String> {
        let style = match node.child("dxf") {
            Some(own) => changes(own, &self.colors),
            None => self.rules.get(node.whole("dxfId")? as usize)?.clone(),
        };
        self.style(style)
    }
}

/// How much a look says.
fn said(style: &CellStyle) -> usize {
    match serde_json::to_value(style) {
        Ok(serde_json::Value::Object(fields)) => fields.len(),
        _ => 0,
    }
}

/// What a look says beyond another one that is under it.
fn beyond(style: &CellStyle, under: &CellStyle) -> CellStyle {
    fn own<T: Clone + PartialEq>(own: &Option<T>, under: &Option<T>) -> Option<T> {
        own.clone().filter(|_| own != under)
    }
    let switch = |own: Option<bool>, under: Option<bool>| match (own, under) {
        (None, Some(true)) => Some(false),
        (own, under) => own.filter(|_| own != under),
    };
    let border = match (&style.border, &under.border) {
        (Some(style), Some(under)) => {
            let border = Border {
                top: own(&style.top, &under.top),
                right: own(&style.right, &under.right),
                bottom: own(&style.bottom, &under.bottom),
                left: own(&style.left, &under.left),
                other: Default::default(),
            };
            Some(border).filter(|border| *border != Border::default())
        }
        (style, _) => style.clone(),
    };
    CellStyle {
        bold: switch(style.bold, under.bold),
        italic: switch(style.italic, under.italic),
        underline: switch(style.underline, under.underline),
        strike: switch(style.strike, under.strike),
        size: own(&style.size, &under.size),
        color: own(&style.color, &under.color),
        fill: own(&style.fill, &under.fill),
        align: own(&style.align, &under.align),
        vertical: own(&style.vertical, &under.vertical),
        wrap: switch(style.wrap, under.wrap),
        indent: own(&style.indent, &under.indent),
        border,
        other: Default::default(),
    }
}

/// A name that says what a style does, such as `bold-on-accent-soft`.
fn words(style: &CellStyle) -> String {
    let mut words: Vec<String> = Vec::new();
    let mut switch = |name: &str, is: Option<bool>| match is {
        Some(true) => words.push(name.into()),
        Some(false) => words.push(format!("no-{name}")),
        None => {}
    };
    switch("bold", style.bold);
    switch("italic", style.italic);
    switch("underline", style.underline);
    switch("strike", style.strike);
    switch("wrap", style.wrap);
    let named = |color: &Color, fixed: &str, before: &str| match color {
        Color::Token(name) => format!("{before}{name}"),
        Color::Fixed(_) => fixed.to_string(),
    };
    words.extend(style.size.map(|size| format!("size-{size}").replace('.', "-")));
    let is_black = style.color == Some(Color::Fixed(Rgb(0, 0, 0)));
    let color = style.color.as_ref().filter(|_| !is_black);
    words.extend(color.map(|color| named(color, "colored", "")));
    words.extend(style.fill.as_ref().map(|color| named(color, "filled", "on-")));
    words.extend(style.align.map(|align| format!("{align:?}").to_lowercase()));
    words.extend(style.vertical.map(|align| format!("{align:?}").to_lowercase()));
    words.extend(style.indent.map(|_| "indented".to_string()));
    words.extend(style.border.as_ref().map(|_| "bordered".to_string()));
    let mut name = words.join("-");
    name.truncate(48);
    let name = name.trim_matches('-');
    if name.is_empty() { "style".into() } else { name.into() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xml::tree;

    const STYLES: &str = r##"<styleSheet>
        <numFmts><numFmt numFmtId="164" formatCode="#,##0.0&quot;x&quot;"/></numFmts>
        <fonts><font><sz val="11"/><color theme="1"/><name val="Calibri"/></font>
          <font><b/><sz val="14"/><color rgb="FF0000FF"/><name val="Calibri"/></font>
          <font><sz val="11"/><color rgb="FF3F3F76"/><name val="Calibri"/></font>
          <font><sz val="11"/><color rgb="FF0000FF"/><name val="Arial"/></font></fonts>
        <fills><fill><patternFill patternType="none"/></fill>
          <fill><patternFill patternType="gray125"/></fill>
          <fill><patternFill patternType="solid"><fgColor rgb="FFFFCC99"/><bgColor indexed="64"/></patternFill></fill></fills>
        <borders><border/><border><top style="hair"><color auto="1"/></top></border></borders>
        <cellStyleXfs><xf/><xf fontId="2" fillId="2"/></cellStyleXfs>
        <cellXfs><xf/><xf fontId="1" numFmtId="164"/>
          <xf fontId="2" fillId="2" xfId="1"/>
          <xf fontId="3" numFmtId="14"/>
          <xf fillId="2" borderId="1"><alignment horizontal="center" wrapText="1" indent="99"/></xf></cellXfs>
        <cellStyles><cellStyle name="Input" xfId="1" builtinId="20"/></cellStyles>
        </styleSheet>"##;

    fn line(looks: &mut Looks, content: Content, at: u32) -> CellLine {
        let mut line = CellLine::new(content);
        looks.dress(&mut line, at, Stand::default());
        line
    }

    #[test]
    fn cells_keep_their_look() {
        let (kit, styles) = (SheetKit::neutral(), tree(STYLES).unwrap());
        let colors = Colors::new(None, Some(&styles), &kit);
        let mut looks = Looks::new(Some(&styles), colors, &kit);
        let text = |text: &str| Content::Text(text.into());

        let plain = line(&mut looks, text("a"), 0);
        assert_eq!((plain.role, plain.style, plain.format), (Some(Role::Label), None, None));
        assert_eq!(line(&mut looks, Content::Number(1.0), 0).role, None);

        let title = line(&mut looks, text("a"), 1);
        assert_eq!(title.style.as_deref(), Some("bold-size-14-colored"));
        assert_eq!(looks.styles.formats[&title.format.unwrap()], "#,##0.0\"x\"");

        // Excel's own style for inputs is the kit's.
        let input = line(&mut looks, Content::Number(1.0), 2);
        assert_eq!((input.role, input.style), (Some(Role::Input), None));

        // So is a number in blue, but not a word.
        let blue = line(&mut looks, Content::Number(1.0), 3);
        assert_eq!((blue.role, blue.style), (Some(Role::Input), None));
        assert_eq!(line(&mut looks, text("a"), 3).role, Some(Role::Label));
        assert_eq!(looks.by_color, 1);
        assert!(looks.odd[3].other_font && looks.get(3).unwrap().is_day);

        let name = line(&mut looks, Content::Blank, 4).style.unwrap();
        let style = &looks.styles.styles[&name];
        assert_eq!(style.color, Some(Color::Fixed(Rgb(0, 0, 0))));
        assert_eq!(
            (style.align, style.wrap, style.indent),
            (Some(Align::Center), Some(true), Some(15))
        );
        assert_eq!(style.border.as_ref().unwrap().top.as_ref().unwrap().line, Line::Dotted);
    }

    #[test]
    fn text_on_a_fixed_fill_reads_in_both_themes() {
        let styles = r#"<styleSheet><fonts><font/><font><color rgb="FFFFFFFF"/></font><font><color rgb="FF0000FF"/></font></fonts>
            <fills><fill/><fill><patternFill patternType="solid"><fgColor rgb="FF123456"/></patternFill></fill><fill><patternFill patternType="solid"><fgColor rgb="FFFFFF00"/></patternFill></fill></fills>
            <cellXfs><xf/><xf fontId="1" fillId="1"/><xf fontId="2" fillId="2"/></cellXfs></styleSheet>"#;
        let styles = crate::xml::tree(styles).unwrap();
        let kit = SheetKit::neutral();
        let colors = Colors::new(None, Some(&styles), &kit);
        let mut looks = Looks::new(Some(&styles), colors, &kit);
        let mut color = |content: Content, at: u32| {
            let mut line = CellLine::new(content);
            looks.dress(&mut line, at, Stand::default());
            let style = &looks.styles.styles[line.style.as_ref().unwrap()];
            (line.role, style.color.clone())
        };
        let white = Some(Color::Fixed(Rgb(255, 255, 255)));
        assert_eq!(color(Content::Text("Bikes".into()), 1).1, white);
        let blue = Some(Color::Fixed(Rgb(0, 0, 255)));
        assert_eq!(color(Content::Number(4.0), 2), (Some(Role::Input), blue));
    }

    #[test]
    fn tints_are_excels() {
        // Office's blue accent as Excel shows it. Excel works in coarser steps, so a part can be one off.
        let cases = [
            (0x4472C4, 0.399_975_585_192_419_2, 0x8EA9DB),
            (0x4472C4, -0.249_977_111_117_893, 0x305496),
            (0xFFFFFF, -0.149_998_474_074_526_2, 0xD9D9D9),
        ];
        for (base, tint, shown) in cases {
            let (Rgb(r, g, b), Rgb(red, green, blue)) = (tinted(rgb(base), tint), rgb(shown));
            let off = [r.abs_diff(red), g.abs_diff(green), b.abs_diff(blue)];
            assert!(off.iter().all(|off| *off <= 1), "{shown:x}: {r} {g} {b}");
        }
    }

    #[test]
    fn times_are_not_days() {
        for code in ["yyyy-mm-dd", "mmm", "m/d", "[$-409]d-mmm;@", "m"] {
            assert!(shows_day(code), "{code}");
        }
        for code in ["h:mm", "mm:ss", "[h]:mm", "\"day\" h", "[Red]h:mm AM/PM"] {
            assert!(!shows_day(code), "{code}");
        }
    }
}
