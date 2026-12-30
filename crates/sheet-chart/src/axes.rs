//! What stands around a plot: value labels, gridlines, category labels and axis titles.

use sheet_model::files::Axis;

use crate::scale::Scale;
use crate::taken::By;
use crate::{Area, Canvas, text};

/// Room between a label and what it belongs to.
pub const PAD: f64 = 6.0;

pub fn title(axis: Option<&Axis>) -> Option<&str> {
    axis.filter(|a| !a.hidden).and_then(|a| a.title.as_deref())
}

pub fn hidden(axis: Option<&Axis>) -> bool {
    axis.is_some_and(|a| a.hidden)
}

impl Canvas<'_> {
    pub(crate) fn widest(&self, labels: &[String]) -> f64 {
        labels.iter().map(|l| text::width(l, self.look.size, false)).fold(0.0, f64::max)
    }

    /// Axis titles lie above the axis they name, where they read without turning the head.
    pub(crate) fn titles(&mut self, area: &mut Area, left: Option<&str>, right: Option<&str>) {
        let size = self.look.size;
        if left.is_none() && right.is_none() {
            // The top label is centred on the top line.
            area.top += size * 0.6;
            return;
        }
        let room = area.width() * if left.is_some() && right.is_some() { 0.48 } else { 1.0 };
        let y = area.top + size;
        for (title, x, anchor) in [(left, area.left, "start"), (right, area.right, "end")] {
            if let Some(title) = title {
                let title = text::shorten(title, size, false, room);
                self.svg.text(x, y, anchor, self.look.text, &title);
            }
        }
        area.top += size * 2.4;
    }

    /// A title centred under the plot.
    pub(crate) fn title_below(&mut self, area: &mut Area, title: Option<&str>) {
        if let Some(title) = title {
            let title = text::shorten(title, self.look.size, false, area.width());
            let (x, y) = ((area.left + area.right) / 2.0, area.bottom - self.look.size * 0.25);
            self.svg.text(x, y, "middle", self.look.text, &title);
            area.bottom -= self.look.size * 1.9;
        }
    }

    /// Lines across the plot, with a label beside each. `right` puts the labels on the other side,
    /// without lines of their own.
    pub(crate) fn rungs(&mut self, plot: Area, scale: &Scale, labels: bool, right: bool) {
        for (&tick, label) in scale.ticks.iter().zip(&scale.labels) {
            let y = plot.bottom - scale.at(tick) * plot.height();
            if let Some(color) = self.look.gridlines.filter(|_| !right) {
                self.svg.line((plot.left, y), (plot.right, y), color);
            }
            if labels {
                let (x, anchor) =
                    if right { (plot.right + PAD, "start") } else { (plot.left - PAD, "end") };
                self.axis_text(x, y + self.look.size * 0.35, anchor, label);
            }
        }
    }

    /// Lines up the plot, with a label under each.
    pub(crate) fn posts(&mut self, plot: Area, scale: &Scale, labels: bool) {
        for (&tick, label) in scale.ticks.iter().zip(&scale.labels) {
            let x = plot.left + scale.at(tick) * plot.width();
            if let Some(color) = self.look.gridlines {
                self.svg.line((x, plot.top), (x, plot.bottom), color);
            }
            if labels {
                let y = plot.bottom + PAD + self.look.size;
                self.axis_text(x, y, "middle", label);
            }
        }
    }

    /// Writes an axis label, unless another one stands there, and keeps its place.
    fn axis_text(&mut self, x: f64, y: f64, anchor: &str, label: &str) {
        let (size, wide) = (self.look.size, text::width(label, self.look.size, false));
        let left = match anchor {
            "start" => x,
            "end" => x - wide,
            _ => x - wide / 2.0,
        };
        let place = Area { left, right: left + wide, top: y - size * 0.8, bottom: y + size * 0.1 };
        if !self.taken.hits(place, |by| by == By::Label) {
            self.taken.take(By::Label, place);
            self.svg.text(x, y, anchor, self.look.text, label);
        }
    }

    /// The axis along the bottom with the most steps, up to eight, whose labels stand clear.
    pub(crate) fn along(&self, width: f64, scale: impl Fn(usize) -> Scale) -> Scale {
        let clear = |scale: &Scale| {
            let each = width / (scale.max - scale.min);
            let wide: Vec<f64> =
                scale.labels.iter().map(|l| text::width(l, self.look.size, false)).collect();
            let gap = |at: usize| (scale.ticks[at] - scale.ticks[at - 1]) * each;
            (1..wide.len())
                .all(|at| gap(at) >= (wide[at - 1] + wide[at]) / 2.0 + self.look.size * 0.7)
        };
        let most = ((width / 90.0) as usize).clamp(2, 8);
        (1..=most).rev().map(&scale).find(clear).unwrap_or_else(|| scale(1))
    }
}
