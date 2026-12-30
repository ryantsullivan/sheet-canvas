//! The small trend line of a KPI tile: the shape of the past, and where it stands now.

use std::fmt::Write;

use sheet_model::CellValue;

use crate::svg::{Svg, n};
use crate::{Look, number};

/// Draws a trend as a line with a dot on its last value. Nothing for fewer than two numbers. It is
/// decoration beside the figure, so it carries no axis and hides from screen readers.
pub fn spark(values: &[CellValue], look: &Look, width: f64, height: f64) -> Option<String> {
    let last = values.iter().rposition(|v| *v != CellValue::Blank)?;
    let points: Vec<Option<f64>> = values[..=last].iter().map(number).collect();
    let known = || points.iter().copied().flatten();
    if known().count() < 2 || !(width > 12.0 && height > 12.0) {
        return None;
    }
    let (lo, hi) = known().fold((f64::MAX, f64::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)));
    const EDGE: f64 = 5.0;
    let x = |at: usize| EDGE + (width - EDGE * 2.0) * at as f64 / last as f64;
    let y = |v: f64| {
        if hi == lo {
            height / 2.0
        } else {
            height - EDGE - (v - lo) / (hi - lo) * (height - EDGE * 2.0)
        }
    };
    let mut path = String::new();
    let mut open = false;
    let mut alone = Vec::new();
    for (at, value) in points.iter().enumerate() {
        if let Some(value) = value {
            let _ = write!(path, "{}{} {}", if open { 'L' } else { 'M' }, n(x(at)), n(y(*value)));
        }
        let next = points.get(at + 1).copied().flatten().is_some();
        if let Some(value) = value.filter(|_| !open && !next && at != last) {
            alone.push((at, value));
        }
        open = value.is_some();
    }
    let color = look.palette[0];
    let mut svg = Svg::default();
    svg.raw(&format!(
        r#"<path d="{path}" stroke="{color}" stroke-opacity="0.6" stroke-width="1.5" stroke-linejoin="round" stroke-linecap="round"/>"#
    ));
    for (at, value) in alone {
        svg.dot(x(at), y(value), 1.5, crate::mix(color, look.surface, 0.4), look.surface);
    }
    // An error at the end is not drawn as if the one before it were the latest.
    if let Some(value) = points[last] {
        svg.dot(x(last), y(value), 3.0, color, look.surface);
    }
    let svg = svg.finish(width, height, &look.font, look.size, "");
    Some(svg.replacen(r#"role="img" aria-label="""#, r#"aria-hidden="true""#, 1))
}
