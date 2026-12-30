//! Colours as a stylesheet writes them, and how well two of them read together (WCAG 2.2).
//!
//! The contrast here is `contrastRatio` in `src/kit/contrast.ts`. More ways to write a colour are
//! read than there, because a kit is often made from an app's own stylesheets.

/// A colour in sRGB, each part from 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    pub r: f64,
    pub g: f64,
    pub b: f64,
    /// 1 is solid.
    pub a: f64,
}

impl Color {
    pub fn rgb(r: f64, g: f64, b: f64) -> Self {
        Self { r, g, b, a: 1.0 }
    }

    /// Read `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`, `rgb()`, `hsl()`, `oklch()`, `oklab()`, and the
    /// names `black`, `white` and `transparent`. Anything else, a `var()` included, is `None`.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim().to_ascii_lowercase();
        if let Some(hex) = text.strip_prefix('#') {
            return parse_hex(hex);
        }
        match text.as_str() {
            "black" => return Some(Self::rgb(0.0, 0.0, 0.0)),
            "white" => return Some(Self::rgb(1.0, 1.0, 1.0)),
            "transparent" => return Some(Self { a: 0.0, ..Self::rgb(0.0, 0.0, 0.0) }),
            _ => {}
        }
        let (name, rest) = text.split_once('(')?;
        let parts: Vec<&str> = rest
            .strip_suffix(')')?
            .split(|c: char| c.is_whitespace() || c == ',' || c == '/')
            .filter(|part| !part.is_empty())
            .collect();
        let (parts, alpha) = match parts[..] {
            [x, y, z] => ([x, y, z], 1.0),
            [x, y, z, a] => ([x, y, z], number(a, 1.0)?),
            _ => return None,
        };
        let [x, y, z] = parts;
        let color = match name {
            "rgb" | "rgba" => {
                let channel = |part| Some(number(part, 255.0)? / 255.0);
                Self::rgb(channel(x)?, channel(y)?, channel(z)?)
            }
            "hsl" | "hsla" => {
                let share = |part: &str| number(part.trim_end_matches('%'), 1.0).map(|n| n / 100.0);
                hsl(angle(x)?, share(y)?, share(z)?)
            }
            "oklch" => {
                Self::from_oklch(Oklch { l: number(x, 1.0)?, c: number(y, 0.4)?, h: angle(z)? })
            }
            "oklab" => from_oklab(number(x, 1.0)?, number(y, 0.4)?, number(z, 0.4)?),
            _ => return None,
        };
        Some(Self { a: alpha.clamp(0.0, 1.0), ..color.clamped() })
    }

    fn clamped(self) -> Self {
        let clamp = |v: f64| v.clamp(0.0, 1.0);
        Self { r: clamp(self.r), g: clamp(self.g), b: clamp(self.b), a: self.a }
    }

    /// `#rrggbb`, or `#rrggbbaa` when it is not solid.
    pub fn hex(self) -> String {
        let byte = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        let solid = format!("#{:02x}{:02x}{:02x}", byte(self.r), byte(self.g), byte(self.b));
        if self.a >= 1.0 { solid } else { format!("{solid}{:02x}", byte(self.a)) }
    }

    /// How it looks when it is drawn over a solid colour.
    pub fn over(self, under: Self) -> Self {
        let mix = |over: f64, under: f64| over * self.a + under * (1.0 - self.a);
        Self::rgb(mix(self.r, under.r), mix(self.g, under.g), mix(self.b, under.b))
    }

    /// The relative luminance of WCAG, from 0 (black) to 1 (white).
    pub fn luminance(self) -> f64 {
        let linear =
            |v: f64| if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
        0.2126 * linear(self.r) + 0.7152 * linear(self.g) + 0.0722 * linear(self.b)
    }

    /// Lightness, strength and hue as people see them, for making one colour from another.
    pub fn oklch(self) -> Oklch {
        let linear =
            |v: f64| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
        let (r, g, b) = (linear(self.r), linear(self.g), linear(self.b));
        let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
        let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
        let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
        let x = 1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s;
        let y = 0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s;
        Oklch {
            l: 0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
            c: x.hypot(y),
            h: y.atan2(x).to_degrees().rem_euclid(360.0),
        }
    }

    /// The nearest colour a screen can show: too strong a colour is made weaker, never another hue.
    pub fn from_oklch(color: Oklch) -> Self {
        let Oklch { l, c, h } = color;
        let at = |c: f64| {
            let (sin, cos) = h.to_radians().sin_cos();
            from_oklab(l, c * cos, c * sin)
        };
        let shows = |color: Self| {
            [color.r, color.g, color.b].iter().all(|v| (-0.0005..=1.0005).contains(v))
        };
        if shows(at(c)) {
            return at(c).clamped();
        }
        let (mut low, mut high) = (0.0, c);
        for _ in 0..24 {
            let middle = (low + high) / 2.0;
            if shows(at(middle)) { low = middle } else { high = middle }
        }
        at(low).clamped()
    }
}

/// A colour by lightness (0 to 1), strength (0 for grey, about 0.37 at most) and hue in degrees.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Oklch {
    pub l: f64,
    pub c: f64,
    pub h: f64,
}

/// The WCAG contrast ratio of a colour on a background, from 1 to 21. One that is not solid is judged
/// as it looks over the background.
pub fn contrast(foreground: Color, background: Color) -> f64 {
    let background = Color { a: 1.0, ..background };
    let (a, b) = (foreground.over(background).luminance(), background.luminance());
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn parse_hex(hex: &str) -> Option<Color> {
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let long = match hex.len() {
        3 | 4 => hex.chars().flat_map(|c| [c, c]).collect(),
        6 | 8 => hex.to_string(),
        _ => return None,
    };
    let part = |i: usize| {
        long.get(i..i + 2)
            .and_then(|p| u8::from_str_radix(p, 16).ok())
            .map(|n| f64::from(n) / 255.0)
    };
    Some(Color { r: part(0)?, g: part(2)?, b: part(4)?, a: part(6).unwrap_or(1.0) })
}

/// A number, or a percentage of `whole`. `none` is 0, as in CSS.
fn number(text: &str, whole: f64) -> Option<f64> {
    let n = match text.strip_suffix('%') {
        Some(share) => share.parse::<f64>().ok()? / 100.0 * whole,
        None if text == "none" => 0.0,
        None => text.parse().ok()?,
    };
    n.is_finite().then_some(n)
}

fn angle(text: &str) -> Option<f64> {
    let turn = text.strip_suffix("turn").map(|t| (t, 360.0));
    let rad = || text.strip_suffix("rad").map(|t| (t, 180.0 / std::f64::consts::PI));
    let (n, unit) = turn.or_else(rad).unwrap_or((text.trim_end_matches("deg"), 1.0));
    Some((number(n, 360.0)? * unit).rem_euclid(360.0))
}

fn hsl(h: f64, s: f64, l: f64) -> Color {
    let (s, l) = (s.clamp(0.0, 1.0), l.clamp(0.0, 1.0));
    let channel = |n: f64| {
        let k = (n + h / 30.0) % 12.0;
        l - s * l.min(1.0 - l) * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
    };
    Color::rgb(channel(0.0), channel(8.0), channel(4.0))
}

/// Not clamped, so that the caller can tell when a screen cannot show it.
fn from_oklab(l: f64, a: f64, b: f64) -> Color {
    let cube = |v: f64| v * v * v;
    let x = cube(l + 0.3963377774 * a + 0.2158037573 * b);
    let y = cube(l - 0.1055613458 * a - 0.0638541728 * b);
    let z = cube(l - 0.0894841775 * a - 1.2914855480 * b);
    let gamma = |v: f64| {
        if v <= 0.0031308 { 12.92 * v } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
    };
    Color::rgb(
        gamma(4.0767416621 * x - 3.3077115913 * y + 0.2309699292 * z),
        gamma(-1.2684380046 * x + 2.6097574011 * y - 0.3413193965 * z),
        gamma(-0.0041960863 * x - 0.7034186147 * y + 1.7076147010 * z),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_a_stylesheet_may_say() {
        for (text, hex) in [
            ("#0B5", "#00bb55"),
            ("#0b5d4b80", "#0b5d4b80"),
            ("rgb(11 93 75 / 50%)", "#0b5d4b80"),
            ("rgba(11, 93, 75, 1)", "#0b5d4b"),
            ("rgb(100%, 0%, 0%)", "#ff0000"),
            ("hsl(210 100% 50%)", "#0080ff"),
            ("hsl(0.5turn, 100%, 25%)", "#008080"),
            ("oklch(0.628 0.2577 29.23)", "#ff0000"),
            ("oklch(100% 0 none)", "#ffffff"),
            ("oklab(0.5198 -0.1403 0.1078)", "#008000"),
            ("White", "#ffffff"),
            ("transparent", "#00000000"),
        ] {
            assert_eq!(Color::parse(text).map(Color::hex).as_deref(), Some(hex), "{text}");
        }
        for text in ["", "#12", "#ggg", "#1234567", "rgb(1 2)", "rgb(a b c)", "var(--x)", "red-ish"]
        {
            assert_eq!(Color::parse(text), None, "{text}");
        }
    }

    #[test]
    fn contrast_is_the_ratio_of_wcag() {
        let ratio = |a: &str, b: &str| contrast(Color::parse(a).unwrap(), Color::parse(b).unwrap());
        assert!((ratio("#000", "#fff") - 21.0).abs() < 1e-9);
        assert!((ratio("#777", "#fff") - 4.478).abs() < 1e-3);
        assert_eq!(ratio("#fff", "#fff"), 1.0);
        // Half-clear black on white is a mid grey.
        assert!((ratio("#00000080", "#fff") - ratio("#7f7f7f", "#fff")).abs() < 1e-9);
    }

    #[test]
    fn a_colour_comes_back_from_oklch_and_a_too_strong_one_keeps_its_hue() {
        for hex in ["#0b5d4b", "#2456c7", "#ffffff", "#000000", "#fbeea6"] {
            assert_eq!(Color::from_oklch(Color::parse(hex).unwrap().oklch()).hex(), hex);
        }
        let blue = Color::parse("#2456c7").unwrap().oklch();
        let strong = Color::from_oklch(Oklch { c: 0.4, ..blue });
        assert!((strong.oklch().h - blue.h).abs() < 1.0);
    }
}
