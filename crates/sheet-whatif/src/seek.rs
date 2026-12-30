//! Finding where a function of one number reaches a goal. The function is a whole workbook, so it can
//! jump, stop short, turn back or show an error, and each try costs a calculation.

/// How many times a search calculates, at most.
const MOST_TRIES: usize = 240;
/// How many points of a given range are looked at first.
const LOOKS: usize = 24;
/// How many steps, each twice the last, a search without a range takes to either side.
const STEPS: i32 = 30;
/// How close counts as there, against the size of the goal and of the starting value.
const CLOSE: f64 = 1e-10;
/// How close counts when no number lies between the last two tries.
const LAST: f64 = 1e-6;
/// How narrow a gap gets, against the starting value, before a crossing that is still far from the goal
/// is a jump. Halving towards 0 would else never end.
const NARROW: f64 = 1e-12;
/// How far apart, in the measure of [`CLOSE`], rounding in larger sums can put two neighbours.
const NOISE: f64 = 100.0;
/// How much steeper than on the whole an outcome can be where it reaches the goal.
const STEEP: f64 = 1e4;

/// What a search came to.
#[derive(Clone, Debug, PartialEq)]
pub struct Sought {
    /// The value that comes closest to the goal, and what it gives. None when nothing gave a number.
    pub best: Option<(f64, f64)>,
    pub reached: bool,
    /// The lowest and highest value tried.
    pub tried: (f64, f64),
    /// Whether every try gave the same.
    pub flat: bool,
    /// The goal lies inside a jump at the best value.
    pub jumps: bool,
}

struct Search<F> {
    f: F,
    goal: f64,
    close: f64,
    /// The size of the starting value.
    unit: f64,
    /// Every try: the value, and how far from the goal it came out.
    seen: Vec<(f64, Option<f64>)>,
    /// The side of a jump over the goal that comes closer to it.
    jump: Option<(f64, f64)>,
}

impl<E, F: FnMut(f64) -> Result<Option<f64>, E>> Search<F> {
    fn at(&mut self, x: f64) -> Result<Option<f64>, E> {
        if let Some((_, off)) = self.seen.iter().find(|(seen, _)| *seen == x) {
            return Ok(*off);
        }
        if self.seen.len() >= MOST_TRIES {
            return Ok(None);
        }
        let off = (self.f)(x)?.filter(|y| y.is_finite()).map(|y| y - self.goal);
        // With a goal of 0 and no number to start from, the first one gives the size.
        if let (0.0, Some(off)) = (self.close, off) {
            self.close = off.abs() * CLOSE;
        }
        self.seen.push((x, off));
        Ok(off)
    }

    fn is_close(&self, off: f64) -> bool {
        off.abs() <= self.close
    }

    /// Closes in on the goal between two values that lie on either side of it. None at a jump.
    fn between(&mut self, mut a: (f64, f64), mut b: (f64, f64)) -> Result<Option<f64>, E> {
        for end in [a, b] {
            if self.is_close(end.1) {
                return Ok(Some(end.0));
            }
        }
        // The Illinois method, with a halving whenever it closes in too slowly.
        let (mut fa, mut fb) = (a.1, b.1);
        let slope = (fb - fa).abs() / (b.0 - a.0).abs();
        let mut halve = false;
        loop {
            let width = (b.0 - a.0).abs();
            let middle = a.0 + (b.0 - a.0) / 2.0;
            let line = b.0 - fb * (b.0 - a.0) / (fb - fa);
            let inside = line > a.0.min(b.0) && line < a.0.max(b.0);
            let x = if halve || !inside { middle } else { line };
            let best = if a.1.abs() < b.1.abs() { a } else { b };
            let near = best.1.abs() <= self.close * LAST / CLOSE;
            let narrow = if near { NARROW * NARROW } else { NARROW };
            if x == a.0 || x == b.0 || width <= narrow * self.unit {
                // Rounding leaves a little between the two sides. A small jump leaves more.
                let rounding = slope * STEEP * (width + f64::EPSILON * best.0.abs());
                if near && (a.1 - b.1).abs() <= rounding + self.close * NOISE {
                    return Ok(Some(best.0));
                }
                if self.jump.is_none_or(|jump| best.1.abs() < jump.1.abs()) {
                    self.jump = Some(best);
                }
                return Ok(None);
            }
            let Some(off) = self.at(x)? else { return Ok(None) };
            if self.is_close(off) {
                return Ok(Some(x));
            }
            if (off > 0.0) == (a.1 > 0.0) {
                (a, fa, fb) = ((x, off), off, fb / 2.0);
            } else {
                (b, fb, fa) = ((x, off), off, fa / 2.0);
            }
            halve = (b.0 - a.0).abs() > width / 2.0;
        }
    }

    /// Looks for a crossing between a value and the one beside it.
    fn cross(&mut self, a: f64, b: f64) -> Result<Option<f64>, E> {
        match (self.at(a)?, self.at(b)?) {
            (Some(x), _) if self.is_close(x) => Ok(Some(a)),
            (_, Some(y)) if self.is_close(y) => Ok(Some(b)),
            (Some(x), Some(y)) if (x > 0.0) != (y > 0.0) => self.between((a, x), (b, y)),
            _ => Ok(None),
        }
    }

    /// Where the outcome turns back close to the goal between two tries, it may still reach it there.
    fn turn(&mut self, range: Option<(f64, f64)>) -> Result<Option<f64>, E> {
        // The value there is now was tried too, and can lie outside the range.
        let inside = |x: &f64| range.is_none_or(|(low, high)| (low..=high).contains(x));
        let seen = self.seen.iter().filter(|(x, _)| inside(x));
        let mut seen: Vec<(f64, f64)> = seen.filter_map(|(x, off)| Some((*x, (*off)?))).collect();
        seen.sort_by(|a, b| a.0.total_cmp(&b.0));
        let turns = seen.windows(3).filter(|w| {
            let side = w[1].1 > 0.0;
            w.iter().all(|p| (p.1 > 0.0) == side)
                && w[1].1.abs() <= w[0].1.abs()
                && w[1].1.abs() <= w[2].1.abs()
                && (w[1].1 != w[0].1 || w[1].1 != w[2].1)
        });
        let Some(turn) = turns.min_by(|a, b| a[1].1.abs().total_cmp(&b[1].1.abs())) else {
            return Ok(None);
        };
        let (mut a, mut best, mut b) = (turn[0], turn[1], turn[2]);
        for _ in 0..60 {
            // The golden section of the longer side.
            let right = b.0 - best.0 > best.0 - a.0;
            let end = if right { b } else { a };
            let x = best.0 + 0.381_966 * (end.0 - best.0);
            if (x - best.0).abs() <= 1e-9 * best.0.abs().max(1e-9) {
                break;
            }
            let Some(off) = self.at(x)? else { return Ok(None) };
            if self.is_close(off) {
                return Ok(Some(x));
            }
            if (off > 0.0) != (best.1 > 0.0) {
                return self.between(best, (x, off));
            }
            if off.abs() < best.1.abs() {
                if right {
                    a = best
                } else {
                    b = best
                }
                best = (x, off);
            } else if right {
                b = (x, off);
            } else {
                a = (x, off);
            }
        }
        Ok(None)
    }

    /// The shortest number that still reaches the goal, for `0.035` and not `0.03499999999`.
    fn plain(&mut self, x: f64) -> Result<f64, E> {
        for digits in [2, 4, 6, 9, 12] {
            let short: f64 = format!("{x:.digits$e}").parse().unwrap_or(x);
            if self.at(short)?.is_some_and(|off| self.is_close(off)) {
                return Ok(short);
            }
        }
        Ok(x)
    }

    fn run(&mut self, start: f64, range: Option<(f64, f64)>) -> Result<Option<f64>, E> {
        if let Some((low, high)) = range {
            let step = (high - low) / LOOKS as f64;
            let mut looks: Vec<f64> = (0..LOOKS).map(|n| low + step * n as f64).collect();
            looks.push(high);
            if start > low && start < high {
                looks.push(start);
            }
            looks.sort_by(f64::total_cmp);
            looks.dedup();
            // From the value there is now, so of several answers the nearest one is found.
            let far = |pair: &(f64, f64)| {
                let (a, b) = (pair.0 - start, pair.1 - start);
                if a <= 0.0 && b >= 0.0 { 0.0 } else { a.abs().min(b.abs()) }
            };
            let mut pairs: Vec<(f64, f64)> = looks.windows(2).map(|w| (w[0], w[1])).collect();
            pairs.sort_by(|a, b| far(a).total_cmp(&far(b)));
            for (a, b) in pairs {
                if let Some(x) = self.cross(a, b)? {
                    return Ok(Some(x));
                }
            }
            return self.turn(range);
        }
        let first = if start == 0.0 { 0.01 } else { start.abs() * 0.01 };
        let (mut below, mut above) = (start, start);
        for n in 0..STEPS {
            let step = first * 2f64.powi(n);
            for (last, next) in [(&mut above, start + step), (&mut below, start - step)] {
                if let Some(x) = self.cross(*last, next)? {
                    return Ok(Some(x));
                }
                *last = next;
            }
        }
        self.turn(None)
    }
}

/// Looks for the value at which `f` gives the goal, nearest first from `start`. `f` gives none where
/// there is no number.
pub fn seek<E>(
    start: f64,
    goal: f64,
    range: Option<(f64, f64)>,
    f: impl FnMut(f64) -> Result<Option<f64>, E>,
) -> Result<Sought, E> {
    let unit = if start == 0.0 { 1.0 } else { start.abs() };
    let mut search = Search { f, goal, close: 0.0, unit, seen: Vec::new(), jump: None };
    let now = search.at(start)?;
    let size = goal.abs().max(now.map_or(0.0, |off| (off + goal).abs()));
    search.close = search.close.max(size * CLOSE);
    let inside = range.is_none_or(|(low, high)| (low..=high).contains(&start));
    let found = match now {
        Some(off) if search.is_close(off) && inside => Some(start),
        _ => search.run(start, range)?,
    };
    let found = match found {
        Some(x) if x != start => {
            let short = search.plain(x)?;
            Some(if range.is_none_or(|(a, b)| (a..=b).contains(&short)) { short } else { x })
        }
        found => found,
    };
    let allowed = |x: &f64| range.is_none_or(|(low, high)| (low..=high).contains(x));
    let tries: Vec<(f64, Option<f64>)> =
        search.seen.iter().copied().filter(|(x, _)| allowed(x)).collect();
    let numbers: Vec<(f64, f64)> =
        tries.iter().filter_map(|(x, off)| Some((*x, (*off)?))).collect();
    // Of equal ones, the first tried, which is the nearest to the value there is now.
    let mut best: Option<(f64, f64)> = None;
    for &(x, off) in &numbers {
        if best.is_none_or(|(_, least)| off.abs() < least.abs()) {
            best = Some((x, off));
        }
    }
    if let Some(x) = found {
        best = numbers.iter().find(|(seen, _)| *seen == x).copied();
    }
    let nearest = best.map_or(f64::INFINITY, |(_, off)| off.abs());
    let jump = search.jump.filter(|(_, off)| found.is_none() && off.abs() <= nearest);
    best = jump.or(best);
    let ends = |pick: fn(f64, f64) -> f64| tries.iter().map(|(x, _)| *x).reduce(pick);
    Ok(Sought {
        best: best.map(|(x, off)| (x, off + goal)),
        reached: found.is_some(),
        tried: (ends(f64::min).unwrap_or(start), ends(f64::max).unwrap_or(start)),
        flat: numbers.len() > 1 && numbers.iter().all(|(_, off)| *off == numbers[0].1),
        jumps: jump.is_some(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(
        start: f64,
        goal: f64,
        range: Option<(f64, f64)>,
        f: impl Fn(f64) -> f64,
    ) -> (Sought, usize) {
        let mut tries = 0;
        let found = seek(start, goal, range, |x| {
            tries += 1;
            Ok::<_, ()>(Some(f(x)))
        });
        (found.unwrap(), tries)
    }

    fn reaches(start: f64, goal: f64, f: impl Fn(f64) -> f64) -> f64 {
        let (found, tries) = run(start, goal, None, f);
        assert!(found.reached, "{found:?}");
        assert!(tries < 130, "{tries} tries");
        found.best.unwrap().0
    }

    #[test]
    fn smooth_functions_are_solved_in_few_tries() {
        assert_eq!(reaches(3.5, 1000.0, |x| x * 320.0 - 120.0), 3.5);
        assert!((reaches(0.05, 2.0, |x| (1.0 + x).powi(10)) - (2f64.powf(0.1) - 1.0)).abs() < 1e-9);
        assert_eq!(reaches(0.0, 5.0, |x| x * 2.0), 2.5);
        assert!((reaches(400.0, -1e6, |x| 5e5 - 12.5 * x) - 120_000.0).abs() < 1e-3);
    }

    #[test]
    fn a_goal_of_nothing_is_reached() {
        assert_eq!(reaches(2.4, 0.0, |x| 462_000.0 * x - 940_000.0 * 1.155), 2.35);
    }

    #[test]
    fn of_several_answers_the_nearest_is_given() {
        assert!((reaches(1.0, 0.0, |x| (x - 3.0) * (x + 20.0)) - 3.0).abs() < 1e-9);
        assert!((reaches(-15.0, 0.0, |x| (x - 3.0) * (x + 20.0)) + 20.0).abs() < 1e-9);
        let (found, _) = run(-15.0, 0.0, Some((0.0, 50.0)), |x| (x - 3.0) * (x + 20.0));
        assert!((found.best.unwrap().0 - 3.0).abs() < 1e-9);
    }

    #[test]
    fn a_price_where_profit_only_just_gets_there_is_found() {
        // The best profit is 1,000 at 30, a little above the goal, between two far apart tries.
        let profit = |price: f64| 1000.0 - (price - 30.0) * (price - 30.0);
        let x = reaches(10.0, 999.99, profit);
        assert!((profit(x) - 999.99).abs() < 1e-6, "{x}");
        let (found, _) = run(10.0, 1200.0, None, profit);
        assert!(!found.reached);
        assert!((found.best.unwrap().0 - 30.0).abs() < 0.01, "{found:?}");
    }

    #[test]
    fn a_jump_is_not_an_answer() {
        let (found, _) = run(10.0, 50.0, None, |x| if x < 12.0 { 0.0 } else { 100.0 });
        assert!(!found.reached && found.jumps, "{found:?}");
        let (found, _) = run(1.0, 0.0, Some((0.5, 5.0)), |x| 1.0 / (x - 2.0));
        assert!(!found.reached, "{found:?}");
    }

    #[test]
    fn a_small_jump_is_not_an_answer_either() {
        let (found, _) = run(700_000.0, 5e6, None, |x| x.ceil() * 7.0);
        assert!(!found.reached && found.jumps, "{found:?}");
        assert!((found.best.unwrap().1 - 5e6).abs() < 7.0, "{found:?}");
        // Rounding in large sums that nearly cancel is no jump.
        let x = reaches(3.0, 0.0, |x| (1e7 + x / 3.0) - 1e7 - 0.7);
        assert!((x - 2.1).abs() < 1e-5, "{x}");
    }

    #[test]
    fn a_goal_beyond_a_pole_is_found() {
        assert!((reaches(400.0, 20.0, |x| 120_000.0 / x) - 6000.0).abs() < 1e-6);
        assert!((reaches(10.0, 10.0, |x| 1000.0 / x) - 100.0).abs() < 1e-6);
        assert!((reaches(-10.0, -10.0, |x| 1000.0 / x) + 100.0).abs() < 1e-6);
        // Close to 0 is a place like any other.
        assert!((reaches(1.0, 1000.0, |x| 1e12 * x) - 1e-9).abs() < 1e-13);
    }

    #[test]
    fn a_goal_out_of_reach_gives_the_closest() {
        let (found, tries) = run(1.0, -5.0, None, |x| x * x);
        assert!(!found.reached && !found.flat && tries <= MOST_TRIES);
        assert!(found.best.unwrap().1 < 1e-6, "{found:?}");
        let (found, _) = run(1.0, 5.0, None, |_| 3.0);
        assert!(!found.reached && found.flat);
        assert_eq!(found.best, Some((1.0, 3.0)));
    }

    #[test]
    fn the_range_is_kept_and_errors_are_stepped_over() {
        let (found, _) = run(1.0, 100.0, Some((0.0, 5.0)), |x| x * 10.0);
        assert_eq!(
            (found.reached, found.best, found.tried),
            (false, Some((5.0, 50.0)), (0.0, 5.0))
        );
        let found = seek(1.0, 3.0, None, |x| Ok::<_, ()>((x >= 0.0).then(|| x.sqrt()))).unwrap();
        assert!(found.reached && (found.best.unwrap().0 - 9.0).abs() < 1e-8);
        // The present value is out of the range, and so is the only answer.
        let (found, _) = run(-15.0, 0.0, Some((0.0, 50.0)), |x| (x + 5.0) * (x + 1.0));
        assert_eq!((found.reached, found.best), (false, Some((0.0, 5.0))));
        let found = seek(1.0, 3.0, None, |_| Ok::<_, ()>(None)).unwrap();
        assert_eq!((found.best, found.reached), (None, false));
    }
}
