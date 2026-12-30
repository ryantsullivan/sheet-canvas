//! Copies what cells accept and their conditional formats along with the cells themselves, as Excel does
//! when they are pasted or filled.

use serde_json::{Map as Json, Value};
use sheet_model::{CellPos, CellRange};

use crate::filter;
use crate::limits::{moved, without};
use crate::session::Draft;

/// A rule is not copied to more places than this, each of which would be a rule of its own.
const MOST_PLACES: usize = 1000;

/// What goes along with cells.
pub(crate) const LISTS: [&str; 2] = ["validation", "conditional"];

/// Cells that were copied. `rows` has the ones that came along, when a filter hid others between them.
pub(crate) struct Copied {
    pub range: CellRange,
    pub rows: Option<Vec<u32>>,
}

/// What [`along`] does when cells are filled. With `around`, the copied cells are a part of the target and
/// stay as they are.
pub(crate) fn fill(draft: &mut Draft, sheet: &str, from: &Copied, target: CellRange, around: bool) {
    let changed = if around { without(target, &[from.range]) } else { vec![target] };
    let changed = changed.into_iter().flat_map(|part| filter::seen(draft, sheet, part)).collect();
    land(draft, sheet, sheet, &[(Places::new(from, target, around), changed)], &LISTS);
}

/// Gives cells the rules that the copied ones on the sheet `other` have, in place of their own. Each block
/// has where it goes, repeated as often as it fits there, and which cells of that change.
pub(crate) fn along(
    draft: &mut Draft,
    sheet: &str,
    other: &str,
    blocks: &[(Copied, CellRange, Vec<CellRange>)],
    lists: &[&str],
) {
    let places =
        blocks.iter().map(|(from, to, changed)| (Places::new(from, *to, false), changed.clone()));
    land(draft, sheet, other, &places.collect::<Vec<_>>(), lists);
}

fn land(
    draft: &mut Draft,
    sheet: &str,
    other: &str,
    blocks: &[(Places, Vec<CellRange>)],
    lists: &[&str],
) {
    let changed: Vec<CellRange> = blocks.iter().flat_map(|(_, changed)| changed.clone()).collect();
    let copied: Vec<CellRange> = blocks.iter().map(|(places, _)| places.range).collect();
    let is_same = other == sheet;
    // Where the cells of a range go. Nothing when these are too many places.
    let places = |range: CellRange| -> Option<Vec<CellRange>> {
        let mut all = Vec::new();
        for (places, changed) in blocks {
            all.extend(places.of(range, changed)?);
        }
        (all.len() <= MOST_PLACES).then_some(all)
    };
    for &name in lists {
        let theirs = list(draft, other, name);
        let own = if is_same { theirs.clone() } else { list(draft, sheet, name) };
        if theirs.is_empty() && own.is_empty() {
            continue;
        }
        let one_by_one = || -> Option<Vec<Value>> {
            let mut new: Vec<Value> = Vec::new();
            for one in &own {
                let (Some(range), Value::Object(rule)) = (range_of(one), one) else {
                    new.push(one.clone());
                    continue;
                };
                let added = if is_same { places(range)? } else { Vec::new() };
                match is_together(rule) {
                    true => new.extend(whole(rule, range, &copied, &changed, added)),
                    false => new.extend(spread(rule, range, &changed, added)),
                }
            }
            for one in theirs.iter().filter(|_| !is_same) {
                let (Some(range), Value::Object(rule)) = (range_of(one), one) else { continue };
                // A part of a scale means nothing by itself.
                if is_together(rule) && !holds(&copied, range) {
                    continue;
                }
                let pieces = joined(places(range)?);
                new.extend(pieces.into_iter().map(|piece| moved(rule, range.start, piece)));
            }
            Some(new)
        };
        // In too many places to have a rule for each, the cells keep those they have.
        let Some(new) = one_by_one().filter(|new| *new != own) else { continue };
        let settings = draft.part(&format!("sheets/{sheet}.json"));
        if new.is_empty() {
            settings.shift_remove(name);
        } else {
            settings.insert(name.into(), new.into());
        }
    }
}

fn list(draft: &mut Draft, sheet: &str, name: &str) -> Vec<Value> {
    let settings = draft.part(&format!("sheets/{sheet}.json"));
    settings.get(name).and_then(Value::as_array).cloned().unwrap_or_default()
}

fn range_of(rule: &Value) -> Option<CellRange> {
    rule.get("range")?.as_str()?.parse().ok()
}

/// Whether a rule compares its cells with each other, so that a part of them would look different.
fn is_together(rule: &Json<String, Value>) -> bool {
    let kind = rule.get("rule").and_then(Value::as_str);
    matches!(kind, Some("colorScale" | "dataBar" | "icons"))
}

/// Whether all cells of a range are in some others.
fn holds(all: &[CellRange], range: CellRange) -> bool {
    without(range, all).is_empty()
}

/// Such a rule once some of its cells were copied to the `added` ones. It takes in those right beside it,
/// and is there a second time when all of its cells were copied. It goes when all of its cells have
/// `changed` into others.
fn whole(
    rule: &Json<String, Value>,
    range: CellRange,
    copied: &[CellRange],
    changed: &[CellRange],
    added: Vec<CellRange>,
) -> Vec<Value> {
    let is_copied = holds(copied, range);
    if holds(changed, range) && !added.iter().any(|part| part.overlaps(&range)) {
        let pieces = if is_copied { joined(added) } else { Vec::new() };
        return pieces.into_iter().map(|piece| moved(rule, range.start, piece)).collect();
    }
    let outside: Vec<CellRange> = added.iter().flat_map(|part| without(*part, &[range])).collect();
    let mut all = outside.clone();
    all.push(range);
    if let [one] = joined(all)[..] {
        return vec![moved(rule, range.start, one)];
    }
    let mut out = vec![rule.clone().into()];
    if is_copied {
        out.extend(joined(outside).into_iter().map(|piece| moved(rule, range.start, piece)));
    }
    out
}

/// A rule once `changed` cells have others, apart from the `added` ones that have it now.
fn spread(
    rule: &Json<String, Value>,
    range: CellRange,
    changed: &[CellRange],
    added: Vec<CellRange>,
) -> Vec<Value> {
    let had: u64 = changed.iter().filter_map(|part| common(range, *part)).map(size).sum();
    let kept: u64 = added.iter().filter_map(|part| common(range, *part)).map(size).sum();
    if had == kept && added.iter().map(|part| size(*part)).sum::<u64>() == kept {
        return vec![rule.clone().into()];
    }
    let mut pieces = without(range, changed);
    pieces.extend(added);
    joined(pieces).into_iter().map(|piece| moved(rule, range.start, piece)).collect()
}

fn size(range: CellRange) -> u64 {
    u64::from(range.rows()) * u64::from(range.cols())
}

fn common(a: CellRange, b: CellRange) -> Option<CellRange> {
    a.overlaps(&b).then(|| {
        CellRange::new(
            CellPos::new(a.start.row.max(b.start.row), a.start.col.max(b.start.col)),
            CellPos::new(a.end.row.min(b.end.row), a.end.col.min(b.end.col)),
        )
    })
}

/// Ranges that lie side by side as one. Those that are the most to the top left come first.
fn joined(mut pieces: Vec<CellRange>) -> Vec<CellRange> {
    // One pass below another, then beside, until nothing changes.
    loop {
        let before = pieces.len();
        for down in [true, false] {
            let key = |r: &CellRange| match down {
                true => (r.start.col, r.end.col, r.start.row),
                false => (r.start.row, r.end.row, r.start.col),
            };
            pieces.sort_by_key(key);
            pieces.dedup_by(|next, one| {
                let meets = match down {
                    true => {
                        (one.start.col, one.end.col) == (next.start.col, next.end.col)
                            && one.end.row + 1 == next.start.row
                    }
                    false => {
                        (one.start.row, one.end.row) == (next.start.row, next.end.row)
                            && one.end.col + 1 == next.start.col
                    }
                };
                if meets {
                    *one = CellRange::new(one.start, next.end);
                }
                meets
            });
        }
        if pieces.len() == before {
            pieces.sort_by_key(|r| (r.start.row, r.start.col));
            return pieces;
        }
    }
}

/// Where copied cells land.
struct Places {
    range: CellRange,
    /// The copied rows that follow each other: the first of them, how many, and how far down in the copy.
    runs: Vec<(u32, u32, u32)>,
    height: u32,
    target: CellRange,
    /// How far into the target the copied cells begin, when they are a part of it.
    into: (i64, i64),
}

impl Places {
    fn new(from: &Copied, target: CellRange, around: bool) -> Self {
        let mut runs: Vec<(u32, u32, u32)> = Vec::new();
        let rows = from.rows.clone();
        let rows = rows.filter(|rows| !rows.is_empty());
        let height = rows.as_ref().map_or(from.range.rows(), |rows| rows.len() as u32);
        match rows {
            None => runs.push((from.range.start.row, height, 0)),
            Some(rows) => {
                for (down, row) in rows.into_iter().enumerate() {
                    match runs.last_mut() {
                        Some((first, many, _)) if *first + *many == row => *many += 1,
                        _ => runs.push((row, 1, down as u32)),
                    }
                }
            }
        }
        let steps = |a: u32, b: u32| if around { i64::from(a) - i64::from(b) } else { 0 };
        let (first, start) = (from.range.start, target.start);
        let into = (steps(first.row, start.row), steps(first.col, start.col));
        Self { range: from.range, runs, height, target, into }
    }

    /// The changed cells whose copied ones are in a range.
    /// Nothing when these are too many places.
    fn of(&self, range: CellRange, changed: &[CellRange]) -> Option<Vec<CellRange>> {
        let Some(part) = common(range, self.range) else { return Some(Vec::new()) };
        let (from, to) = (self.target.start, self.target.end);
        let mut rows = Vec::new();
        for (first, many, down) in &self.runs {
            let (top, bottom) = (part.start.row.max(*first), part.end.row.min(first + many - 1));
            if top <= bottom {
                let start = i64::from(top - first + down) + self.into.0;
                rows.extend(laps(start, bottom - top + 1, self.height, (from.row, to.row)));
            }
        }
        let start = i64::from(part.start.col - self.range.start.col) + self.into.1;
        let cols = laps(start, part.cols(), self.range.cols(), (from.col, to.col));
        if rows.len() * cols.len() > MOST_PLACES {
            return None;
        }
        let all = rows.iter().flat_map(|(top, bottom)| {
            cols.iter().map(|(left, right)| {
                CellRange::new(CellPos::new(*top, *left), CellPos::new(*bottom, *right))
            })
        });
        Some(
            all.flat_map(|one| changed.iter().filter_map(move |part| common(one, *part))).collect(),
        )
    }
}

/// The lines from one to another that `many` lines cover, which begin `start` after the first and come
/// again after every `every` lines, before it too.
fn laps(start: i64, many: u32, every: u32, (from, to): (u32, u32)) -> Vec<(u32, u32)> {
    if many >= every {
        return vec![(from, to)];
    }
    let (first, last) = (i64::from(from), i64::from(to));
    let mut at = first + start.rem_euclid(i64::from(every)) - i64::from(every);
    let mut out = Vec::new();
    while at <= last && out.len() <= MOST_PLACES {
        let (top, bottom) = (at.max(first), (at + i64::from(many) - 1).min(last));
        if top <= bottom {
            out.push((top as u32, bottom as u32));
        }
        at += i64::from(every);
    }
    out
}
