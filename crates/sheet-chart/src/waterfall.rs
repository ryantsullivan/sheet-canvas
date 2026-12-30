//! A waterfall: how steps lead from one total to the next. Here is what its bars are; `plot` draws them.

use sheet_model::files::{Chart, Way};
use sheet_model::style::Rgb;

use crate::{Look, entry_color, mix};

/// What a bar is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Total,
    Up,
    Down,
}

impl Step {
    pub const ALL: [Self; 3] = [Self::Total, Self::Up, Self::Down];

    pub fn of(is_total: bool, value: f64) -> Self {
        match (is_total, value < 0.0) {
            (true, _) => Self::Total,
            (false, true) => Self::Down,
            (false, false) => Self::Up,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Total => "Total",
            Self::Up => "Increase",
            Self::Down => "Decrease",
        }
    }
}

/// What a cell says.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Value {
    Known(f64),
    /// Nothing, which is no step.
    Blank,
    /// A text or an error, which could be any number.
    Unknown,
}

/// Where the bars are.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Levels {
    /// Where each bar begins and ends.
    pub levels: Vec<Option<(f64, f64)>>,
    /// How many steps have no place, since the level they begin at is not known.
    pub lost: usize,
    /// The first total that is not what the steps before it come to, and what they do come to.
    pub apart: Option<(usize, f64)>,
}

/// `totals` are places from 0.
pub fn levels(values: &[Value], totals: &[usize]) -> Levels {
    let mut out = Levels::default();
    let mut level = Some(0.0);
    let mut has_begun = false;
    for (at, value) in values.iter().enumerate() {
        let is_total = totals.contains(&at);
        let bar = match (*value, is_total) {
            (Value::Blank, _) => None,
            (Value::Unknown, _) => {
                level = None;
                None
            }
            (Value::Known(total), true) => {
                if let Some(level) = level.filter(|level| has_begun && !is_close(*level, total)) {
                    out.apart = out.apart.or(Some((at, level)));
                }
                level = Some(total);
                Some((0.0, total))
            }
            (Value::Known(step), false) => match level {
                Some(from) => {
                    let to = from + step;
                    level = Some(to);
                    Some((from, to))
                }
                None => {
                    out.lost += 1;
                    None
                }
            },
        };
        has_begun |= *value != Value::Blank;
        out.levels.push(bar);
    }
    out
}

/// Whether a total is what its steps come to, but for how numbers are rounded.
fn is_close(level: f64, total: f64) -> bool {
    (level - total).abs() <= level.abs().max(total.abs()).max(1e-9) * 1e-6
}

/// Which values are totals when nobody said so: the first, each that is what those before it come to, and
/// each that `is_total` knows to be one.
pub fn guess(values: &[Value], is_total: &dyn Fn(usize) -> bool) -> Vec<usize> {
    let mut out = Vec::new();
    // Nobody knows it after what is not a number, until the next total.
    let mut level = Some(0.0);
    let mut steps = 0;
    for (at, value) in values.iter().enumerate() {
        let known = match *value {
            Value::Blank => continue,
            Value::Known(n) => Some(n),
            Value::Unknown => None,
        };
        let is_first = out.is_empty() && steps == 0 && known.is_some();
        let is_sum =
            steps > 0 && known.zip(level).is_some_and(|(n, level)| n != 0.0 && is_close(level, n));
        if is_first || is_total(at) || is_sum {
            out.push(at);
            (level, steps) = (known, 0);
        } else {
            level = level.zip(known).map(|(level, n)| level + n);
            steps += 1;
        }
    }
    out
}

/// The colour of a kind of bar: the series' own for totals, and the kit's for good and bad.
pub fn step_color(spec: &Chart, look: &Look, step: Step) -> Rgb {
    let is_good = match step {
        Step::Total => return entry_color(spec, look, 0),
        Step::Up => true,
        Step::Down => false,
    } != (spec.series.first().and_then(|s| s.good) == Some(Way::Down));
    look.verdict(is_good)
}

/// The colour of one bar, which steps back when others are to stand out.
pub fn color(spec: &Chart, look: &Look, step: Step, at: usize) -> Rgb {
    let own = step_color(spec, look, step);
    match spec.series.first().map(|s| &s.highlight[..]) {
        Some(lit) if !lit.is_empty() && !lit.contains(&(at as u32 + 1)) => {
            mix(own, look.surface, 0.6)
        }
        _ => own,
    }
}

#[cfg(test)]
mod tests {
    use super::Value::{Blank, Known, Unknown};
    use super::*;

    #[test]
    fn steps_begin_where_the_last_one_ended() {
        let values = [Known(100.0), Known(30.0), Blank, Known(-50.0), Known(80.0), Known(-90.0)];
        let found = levels(&values, &[0, 4]);
        let bars = [
            Some((0.0, 100.0)),
            Some((100.0, 130.0)),
            None,
            Some((130.0, 80.0)),
            Some((0.0, 80.0)),
            Some((80.0, -10.0)),
        ];
        assert_eq!((&found.levels[..], found.lost, found.apart), (&bars[..], 0, None));
        // Without a total at the start, the first step begins at zero.
        assert_eq!(levels(&values[..2], &[]).levels[1], Some((100.0, 130.0)));
    }

    #[test]
    fn a_level_nobody_knows_is_never_drawn() {
        let values = [Known(100.0), Unknown, Known(5.0), Known(90.0), Known(1.0)];
        let found = levels(&values, &[0, 3]);
        let bars = [Some((0.0, 100.0)), None, None, Some((0.0, 90.0)), Some((90.0, 91.0))];
        assert_eq!((&found.levels[..], found.lost, found.apart), (&bars[..], 1, None));
        assert_eq!(levels(&[Known(10.0), Known(5.0), Known(16.0)], &[0, 2]).apart, Some((2, 15.0)));
    }

    #[test]
    fn finds_the_totals() {
        let of = |values: &[f64]| {
            guess(&values.iter().copied().map(Known).collect::<Vec<_>>(), &|_| false)
        };
        assert_eq!(of(&[100.0, 30.0, -50.0, 80.0]), [0, 3]);
        assert_eq!(of(&[0.1, 0.2, 0.3, 5.0, 5.3]), [0, 2, 4]);
        // The same number twice is a step first.
        assert_eq!(of(&[5.0, 5.0, 10.0]), [0, 2]);
        assert_eq!(guess(&[Blank, Known(4.0), Unknown, Known(4.0)], &|_| false), [1]);
        assert_eq!(guess(&[Known(4.0), Unknown, Unknown], &|at| at == 2), [0, 2]);
        assert_eq!(
            guess(&[Known(9.0), Known(4.0), Known(5.0), Known(1.0), Known(6.0)], &|at| at == 2),
            [0, 2, 4]
        );
    }
}
