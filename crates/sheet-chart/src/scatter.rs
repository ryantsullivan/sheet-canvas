//! Scatter charts: two value axes, and a dot for each pair of numbers.

use sheet_model::CellValue;

use crate::axes::{PAD, hidden, title};
use crate::scale::{Scale, Want};
use crate::taken::By;
use crate::{Area, Canvas, MOST_POINTS, Spot, SpotValue, number, show, text};

const RADIUS: f64 = 4.5;

impl Canvas<'_> {
    /// Draws the chart. Returns false when its labels leave no room for the plot.
    pub(crate) fn scatter(&mut self, mut area: Area) -> bool {
        // Every pair that can be drawn: its series, its place in the ranges, and the two numbers.
        let mut dots: Vec<(usize, usize, f64, f64)> = Vec::new();
        let mut lost = 0;
        for (s, series) in self.data.series.iter().enumerate().take(self.spec.series.len()) {
            for (at, y) in series.values.iter().enumerate().take(MOST_POINTS) {
                // Without x values the points are numbered, as Excel does.
                let x = if series.x.is_empty() {
                    Some((at + 1) as f64)
                } else {
                    series.x.get(at).and_then(number)
                };
                match (x, number(y)) {
                    (Some(x), Some(y)) => dots.push((s, at, x, y)),
                    (None, Some(_)) => lost += 1,
                    _ => {}
                }
            }
        }
        if lost > 0 {
            let points =
                if lost == 1 { "1 point has".into() } else { format!("{lost} points have") };
            self.out.notes.push(format!("{points} no number along the bottom, not drawn."));
        }
        if dots.is_empty() {
            self.nothing(area, "There are no pairs of numbers to draw yet.");
            return true;
        }
        let axes = self.spec.axes.clone();
        let (bottom, left) =
            axes.as_ref().map_or((None, None), |a| (a.category.as_ref(), a.value.as_ref()));
        let size = self.look.size;
        let (start, end) = (area.left, area.right);
        self.titles(&mut area, title(left), None);
        self.title_below(&mut area, title(bottom));
        if !hidden(bottom) {
            area.bottom -= size + PAD;
        }
        let first = &self.data.series[dots[0].0];
        let span = |pick: fn(&(usize, usize, f64, f64)) -> f64| {
            let values = dots.iter().map(pick);
            values.fold((f64::MAX, f64::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)))
        };
        let scale =
            |axis: Option<&sheet_model::files::Axis>, cells: Option<&str>, span, steps: usize| {
                let format = self.axis_format(axis.and_then(|a| a.format.as_ref()), cells);
                let want = Want {
                    span: Some(span),
                    zero: false,
                    min: axis.and_then(|a| a.min),
                    max: axis.and_then(|a| a.max),
                    steps,
                };
                Scale::new(want, format.as_ref())
            };
        let up = scale(
            left,
            first.format.as_deref(),
            span(|d| d.3),
            ((area.height() / 44.0) as usize).clamp(2, 8),
        );
        if !hidden(left) {
            area.left += self.widest(&up.labels) + PAD;
        }
        let along = self.along(area.width() * 0.9, |steps| {
            scale(bottom, first.x_format.as_deref(), span(|d| d.2), steps)
        });
        if !hidden(bottom) {
            area.left = area.left.max(start + self.widest(&along.labels[..1]) / 2.0);
        }
        let last = if hidden(bottom) { &[] } else { &along.labels[along.labels.len() - 1..] };
        area.right -= (self.widest(last) / 2.0).max(RADIUS);
        if !area.is_enough() {
            return false;
        }
        self.rungs(area, &up, !hidden(left), false);
        self.posts(area, &along, !hidden(bottom));
        self.svg.line((area.left, area.bottom), (area.right, area.bottom), self.look.axis);

        let mut past = 0;
        let mut labels = Vec::new();
        let formats: Vec<_> = (0..self.data.series.len())
            .map(|s| {
                (self.format(s), self.data.series[s].x_format.as_deref().and_then(crate::parse))
            })
            .collect();
        for (s, (format, across_format)) in formats.iter().enumerate().take(self.spec.series.len())
        {
            self.svg.open(s);
            for &(_, at, x, y) in dots.iter().filter(|d| d.0 == s) {
                if !along.holds(x) || !up.holds(y) {
                    past += 1;
                    continue;
                }
                let (px, py) = (
                    area.left + along.at(x) * area.width(),
                    area.bottom - up.at(y) * area.height(),
                );
                self.svg.dot(px, py, RADIUS, self.point_color(s, at), self.look.surface);
                let dot = Area {
                    left: px - RADIUS,
                    right: px + RADIUS,
                    top: py - RADIUS,
                    bottom: py + RADIUS,
                };
                self.taken.take(By::Line(s), dot);
                let name = |axis, or: &str| title(axis).unwrap_or(or).to_string();
                let across = show(across_format.as_ref(), &CellValue::Number(x));
                let text = show(format.as_ref(), &CellValue::Number(y));
                if self.spec.series[s].labels {
                    labels.push((s, px, py, text.clone()));
                }
                let named = self.data.categories.get(at).filter(|c| !c.text.is_empty());
                self.out.spots.push(Spot {
                    // A target that a finger can meet.
                    x: px - 12.0,
                    y: py - 12.0,
                    width: 24.0,
                    height: 24.0,
                    label: match named {
                        Some(category) => category.text.clone(),
                        None => format!("{}: {across}", name(bottom, "Across")),
                    },
                    index: at,
                    values: vec![SpotValue {
                        entry: s,
                        text,
                        share: None,
                        at: Some((px, py)),
                        color: None,
                    }],
                });
            }
            self.svg.close();
        }
        // A label that would lie on another point or label is left out.
        for (s, px, py, label) in labels {
            let wide = text::width(&label, size, false);
            let beside = |left: f64| {
                let (top, bottom) = (py - size * 0.6, py + size * 0.5);
                Area { left, right: left + wide, top, bottom }
            };
            let places = [beside(px + 8.0), beside(px - 8.0 - wide)];
            let free = |place: &&Area| {
                place.left >= area.left && place.right <= end && !self.taken.hits(**place, |_| true)
            };
            let Some(&place) = places.iter().find(free) else { continue };
            self.taken.take(By::Label, place);
            self.svg.open(s);
            self.svg.text(place.left, py + size * 0.35, "start", self.look.text, &label);
            self.svg.close();
        }
        self.note_past(past);
        self.out.nearest = true;
        true
    }
}
