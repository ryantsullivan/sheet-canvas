//! Colour values from kit tokens, and how well they read on each other.

use sheet_model::style::Rgb;

/// Read a token's colour: `#rgb`, `#rrggbb` (with or without alpha), `rgb()` or `rgba()`. A
/// translucent colour is laid over `under`, since a cell in a spreadsheet file has no transparency.
pub fn parse(value: &str, under: Rgb) -> Option<Rgb> {
    let value = value.trim().to_ascii_lowercase();
    let ([r, g, b], alpha) =
        if let Some(hex) = value.strip_prefix('#') { hex_parts(hex)? } else { rgb_parts(&value)? };
    let mix = |over: f64, under: u8| {
        (over * alpha + f64::from(under) * (1.0 - alpha)).round().clamp(0.0, 255.0) as u8
    };
    Some(Rgb(mix(r, under.0), mix(g, under.1), mix(b, under.2)))
}

fn hex_parts(hex: &str) -> Option<([f64; 3], f64)> {
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let long = match hex.len() {
        3 | 4 => hex.chars().flat_map(|c| [c, c]).collect(),
        6 | 8 => hex.to_string(),
        _ => return None,
    };
    let part = |i: usize| u8::from_str_radix(long.get(i..i + 2)?, 16).ok().map(f64::from);
    Some(([part(0)?, part(2)?, part(4)?], part(6).map_or(1.0, |a| a / 255.0)))
}

fn rgb_parts(value: &str) -> Option<([f64; 3], f64)> {
    let inner = value.strip_prefix("rgba").or_else(|| value.strip_prefix("rgb"))?.trim();
    let inner = inner.strip_prefix('(')?.strip_suffix(')')?;
    let parts: Vec<&str> = inner.split([' ', ',', '/']).filter(|p| !p.is_empty()).collect();
    let number = |part: &str, whole: f64| {
        let value = match part.strip_suffix('%') {
            Some(percent) => percent.parse::<f64>().ok()? / 100.0 * whole,
            None => part.parse().ok()?,
        };
        value.is_finite().then(|| value.clamp(0.0, whole))
    };
    let alpha = match parts.len() {
        3 => 1.0,
        4 => number(parts[3], 1.0)?,
        _ => return None,
    };
    Some(([number(parts[0], 255.0)?, number(parts[1], 255.0)?, number(parts[2], 255.0)?], alpha))
}

fn linear(channel: u8) -> f64 {
    let c = f64::from(channel) / 255.0;
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

/// The WCAG contrast ratio of two colours, from 1 to 21.
pub fn contrast(a: Rgb, b: Rgb) -> f64 {
    let luminance = |c: Rgb| 0.2126 * linear(c.0) + 0.7152 * linear(c.1) + 0.0722 * linear(c.2);
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// How different two colours look: their distance in the Oklab space, where black to white is 1.
pub fn difference(a: Rgb, b: Rgb) -> f64 {
    let lab = |c: Rgb| {
        let (r, g, b) = (linear(c.0), linear(c.1), linear(c.2));
        let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
        let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
        let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
        [
            0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
            1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s,
            0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s,
        ]
    };
    let (a, b) = (lab(a), lab(b));
    a.iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum::<f64>().sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHITE: Rgb = Rgb(255, 255, 255);
    const BLACK: Rgb = Rgb(0, 0, 0);

    #[test]
    fn reads_the_colour_forms_kits_use() {
        for (text, rgb) in [
            ("#2b5a87", Rgb(0x2b, 0x5a, 0x87)),
            ("#FFF", WHITE),
            ("rgb(43, 90, 135)", Rgb(43, 90, 135)),
            ("rgb(100% 0% 0%)", Rgb(255, 0, 0)),
            ("#00000080", Rgb(127, 127, 127)),
            ("rgb(0 0 0 / 0.5)", Rgb(128, 128, 128)),
        ] {
            assert_eq!(parse(text, WHITE), Some(rgb), "{text}");
        }
        for bad in ["red", "#12", "#ééé", "rgb(1,2)", "rgb(a,b,c)", "hsl(1 2 3)", ""] {
            assert_eq!(parse(bad, WHITE), None, "{bad}");
        }
    }

    #[test]
    fn contrast_and_difference_have_known_ends() {
        assert!((contrast(BLACK, WHITE) - 21.0).abs() < 0.01);
        assert!((contrast(WHITE, WHITE) - 1.0).abs() < 0.01);
        assert!((difference(BLACK, WHITE) - 1.0).abs() < 0.01);
        assert!(difference(WHITE, WHITE) < 0.001);
    }
}
