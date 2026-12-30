//! Pies and doughnuts: the parts of one whole.

use std::f64::consts::{FRAC_PI_2, TAU};

use sheet_model::CellValue;
use sheet_model::files::ChartKind;

use crate::plot::ink;
use crate::svg::n;
use crate::{Area, Canvas, Spot, SpotValue, share, show, text, unknown};

const HOLE: f64 = 0.6;

impl Canvas<'_> {
    pub(crate) fn pie(&mut self, area: Area) {
        let count = self.count();
        if self.spec.series.len() > 1 {
            self.out.notes.push("A pie draws one series, so only the first is drawn.".into());
        }
        // Every share depends on the whole, so one part that is not known spoils them all.
        let values: Vec<&CellValue> = (0..count).map(|c| self.value(0, c)).collect();
        let error = values.iter().any(|v| unknown(v));
        let below = (0..count).any(|c| self.number(0, c).is_some_and(|v| v < 0.0));
        let whole: f64 = (0..count).filter_map(|c| self.number(0, c)).sum();
        let format = self.format(0);
        for c in 0..count {
            let text = show(format.as_ref(), self.value(0, c));
            let part = self.number(0, c).filter(|_| !error && !below && whole > 0.0);
            let share = part.map(|v| share(v, whole));
            let values = vec![SpotValue { entry: c, text, share, at: None, color: None }];
            self.out.spots.push(Spot {
                label: self.category(c),
                index: c,
                values,
                ..Spot::default()
            });
        }
        let why = if error {
            "A part is not a number, so the shares are not known."
        } else if below {
            "A part is below zero, which a pie cannot show."
        } else if whole <= 0.0 {
            "The parts come to nothing, so there is nothing to divide."
        } else {
            ""
        };
        if !why.is_empty() {
            self.out.notes.push(why.into());
            let spots = std::mem::take(&mut self.out.spots);
            self.nothing(area, why);
            // The values can still be read, one by one.
            self.out.spots = spots;
            return;
        }

        let (cx, cy) = ((area.left + area.right) / 2.0, (area.top + area.bottom) / 2.0);
        let radius = area.width().min(area.height()) / 2.0 - 2.0;
        let hole = if self.spec.kind == ChartKind::Doughnut { radius * HOLE } else { 0.0 };
        let point =
            |angle: f64, radius: f64| (cx + radius * angle.cos(), cy + radius * angle.sin());
        let write = |(x, y): (f64, f64)| format!("{} {}", n(x), n(y));
        let mut start = -FRAC_PI_2;
        for c in 0..count {
            let part = self.number(0, c).unwrap_or(0.0) / whole;
            if part <= 0.0 {
                continue;
            }
            let end = start + part * TAU;
            // By way of its middle, because an arc that ends where it starts is not drawn.
            let arc = |radius: f64, to: [f64; 2], sweep: u8| {
                let r = n(radius);
                to.map(|angle| format!("A{r} {r} 0 0 {sweep} {}", write(point(angle, radius))))
                    .concat()
            };
            let middle = (start + end) / 2.0;
            let mut path =
                format!("M{}{}", write(point(start, radius)), arc(radius, [middle, end], 1));
            if hole > 0.0 {
                let back = arc(hole, [middle, start], 0);
                path += &format!("L{}{back}Z", write(point(end, hole)));
            } else {
                path += &format!("L{} {}Z", n(cx), n(cy));
            }
            let fill = self.point_color(0, c);
            let (edge, line) = if part > 0.9999 { (fill, 0) } else { (self.look.surface, 2) };
            self.svg.open(c);
            self.svg.raw(&format!(
                r#"<path data-at="{c}" d="{path}" fill="{fill}" stroke="{edge}" stroke-width="{line}" stroke-linejoin="round"/>"#
            ));
            self.svg.close();

            let out = if hole > 0.0 { (radius + hole) / 2.0 } else { radius * 0.65 };
            let (x, y) = point(middle, out);
            let spot = &mut self.out.spots[c];
            spot.values[0].at = Some((x, y));
            (spot.x, spot.y, spot.width, spot.height) = (x - 12.0, y - 12.0, 24.0, 24.0);
            if self.spec.series[0].labels {
                let label = share(part, 1.0);
                let size = self.look.size;
                let wide = text::width(&label, size, false) + 6.0;
                // The slice has to be as wide as the text where the text stands.
                let across =
                    if part >= 0.5 { radius } else { 2.0 * out * ((end - start) / 2.0).sin() };
                let deep = if hole > 0.0 { radius - hole } else { radius };
                if across >= wide.max(size * 1.4) && deep >= wide {
                    self.svg.text(x, y + size * 0.35, "middle", ink(fill), &label);
                }
            }
            start += part * TAU;
        }
    }
}
