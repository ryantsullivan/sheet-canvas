//! Writes SVG, with every number short and every text escaped.

use std::fmt::Write;

use sheet_model::style::Rgb;

#[derive(Default)]
pub struct Svg {
    out: String,
    /// Labels, written after every mark so none covers them.
    labels: String,
}

/// A coordinate, to a hundredth of a pixel.
pub fn n(value: f64) -> String {
    format!("{}", (value * 100.0).round() / 100.0 + 0.0)
}

pub fn hex(color: Rgb) -> String {
    color.to_string()
}

pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\t' | '\n' | '\r' => out.push(' '),
            // XML has no way to write these.
            c if c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}') => {}
            c => out.push(c),
        }
    }
    out
}

impl Svg {
    pub fn raw(&mut self, markup: &str) {
        self.out.push_str(markup);
    }

    /// Opens a group for the marks of one entry, so the page can bring it forward.
    pub fn open(&mut self, entry: usize) {
        let _ = write!(self.out, r#"<g data-entry="{entry}">"#);
    }

    pub fn close(&mut self) {
        self.out.push_str("</g>");
    }

    pub fn line(&mut self, from: (f64, f64), to: (f64, f64), color: Rgb) {
        let _ = write!(
            self.out,
            r#"<path d="M{} {}L{} {}" stroke="{color}" stroke-width="1"/>"#,
            n(from.0),
            n(from.1),
            n(to.0),
            n(to.1)
        );
    }

    pub fn dot(&mut self, x: f64, y: f64, radius: f64, fill: Rgb, ring: Rgb) {
        let _ = write!(
            self.out,
            r#"<circle cx="{}" cy="{}" r="{}" fill="{fill}" stroke="{ring}" stroke-width="2" paint-order="stroke"/>"#,
            n(x),
            n(y),
            n(radius)
        );
    }

    pub fn text(&mut self, x: f64, y: f64, anchor: &str, color: Rgb, text: &str) {
        if !text.is_empty() {
            let _ = write!(
                self.labels,
                r#"<text x="{}" y="{}" text-anchor="{anchor}" fill="{color}">{}</text>"#,
                n(x),
                n(y),
                escape(text)
            );
        }
    }

    /// A patch behind a label, over the marks.
    pub fn plate(&mut self, x: f64, y: f64, width: f64, height: f64, color: Rgb) {
        let _ = write!(
            self.labels,
            r#"<rect x="{}" y="{}" width="{}" height="{}" rx="3" fill="{color}"/>"#,
            n(x),
            n(y),
            n(width),
            n(height)
        );
    }

    /// Text in a size of its own.
    #[allow(clippy::too_many_arguments)]
    pub fn styled(
        &mut self,
        x: f64,
        y: f64,
        anchor: &str,
        color: Rgb,
        text: &str,
        size: f64,
        bold: bool,
    ) {
        let weight = if bold { 600 } else { 400 };
        let _ = write!(
            self.labels,
            r#"<text x="{}" y="{}" text-anchor="{anchor}" fill="{color}" font-size="{}" font-weight="{weight}">{}</text>"#,
            n(x),
            n(y),
            n(size),
            escape(text)
        );
    }

    pub fn finish(self, width: f64, height: f64, font: &str, size: f64, alt: &str) -> String {
        let font = font.replace(['\'', '"', '\\'], "");
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{0}" height="{1}" viewBox="0 0 {0} {1}" role="img" aria-label="{2}" font-family="{3}" font-size="{4}" fill="none">{5}{6}</svg>"#,
            n(width),
            n(height),
            escape(alt),
            escape(&format!("'{font}', 'Inter Variable', Inter, sans-serif")),
            n(size),
            self.out,
            self.labels
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_from_cells_cannot_become_markup() {
        assert_eq!(escape("<b a=\"1\">&\u{0}\n"), "&lt;b a=&quot;1&quot;&gt;&amp; ");
        assert_eq!((n(-0.001), n(12.3456)), ("0".to_string(), "12.35".to_string()));
    }
}
