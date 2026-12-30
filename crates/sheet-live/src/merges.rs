//! Merged cells: ranges in a sheet's settings that show as one cell, which is their first.

use serde_json::Value;
use sheet_model::{CellPos, CellRange};

use crate::session::{Draft, Refused};
use crate::target;

/// The merged cells that a sheet's settings list, from the top. One that overlaps another or is a
/// single cell is no merged cell.
pub fn listed(settings: Option<&Value>) -> Vec<CellRange> {
    let list = settings.and_then(|settings| settings.get("merges")?.as_array());
    let read = list.into_iter().flatten().filter_map(|range| target::range(range.as_str()?));
    apart(read.collect())
}

fn apart(mut all: Vec<CellRange>) -> Vec<CellRange> {
    all.retain(|range| range.start != range.end);
    all.sort_by_key(|range| (range.start.row, range.start.col));
    // The ones that reach down to the row being looked at.
    let mut near: Vec<CellRange> = Vec::new();
    all.retain(|range| {
        near.retain(|other| other.end.row >= range.start.row);
        let free = !near.iter().any(|other| other.overlaps(range));
        if free {
            near.push(*range);
        }
        free
    });
    all
}

/// The merged cells of a sheet as the draft has them.
pub fn on(draft: &Draft, id: &str) -> Vec<CellRange> {
    let path = format!("sheets/{id}.json");
    listed(match draft.parts.get(&path) {
        Some(part) => part.as_ref(),
        None => draft.session().files().parts.get(&path),
    })
}

fn write(draft: &mut Draft, id: &str, merges: &[CellRange]) {
    let part = draft.part(&format!("sheets/{id}.json"));
    if merges.is_empty() {
        part.shift_remove("merges");
        return;
    }
    let merges = merges.iter().map(|range| Value::from(range.to_string()));
    part.insert("merges".into(), merges.collect());
}

/// Splits every merged cell that the ranges touch.
pub fn split(draft: &mut Draft, id: &str, ranges: &[CellRange]) {
    let mut merges = on(draft, id);
    let before = merges.len();
    merges.retain(|merge| !ranges.iter().any(|range| range.overlaps(merge)));
    if merges.len() != before {
        write(draft, id, &merges);
    }
}

/// Lists new merged cells, in place of the ones that they touch.
pub fn add(draft: &mut Draft, id: &str, ranges: &[CellRange]) -> Result<(), Refused> {
    split(draft, id, ranges);
    let mut merges = on(draft, id);
    merges.extend(ranges);
    let merges = apart(merges);
    // Only one of the new ones can be in the way of another now.
    if !ranges.iter().all(|range| range.start == range.end || merges.contains(range)) {
        return Err(Refused("Merged cells cannot overlap.".into()));
    }
    write(draft, id, &merges);
    Ok(())
}

/// Gives a sheet the merged cells it had before a block was moved, where they are now: those in the
/// block go along, and those that it lands on are split.
pub fn relocate(
    draft: &mut Draft,
    id: &str,
    before: Vec<CellRange>,
    from: CellRange,
    over: CellRange,
) {
    if before.is_empty() {
        return;
    }
    let (down, right) = (
        i64::from(over.start.row) - i64::from(from.start.row),
        i64::from(over.start.col) - i64::from(from.start.col),
    );
    let moved = |mut pos: CellPos| {
        pos.row = (i64::from(pos.row) + down) as u32;
        pos.col = (i64::from(pos.col) + right) as u32;
        pos
    };
    let (along, mut merges): (Vec<_>, Vec<_>) = before
        .into_iter()
        .partition(|merge| from.contains(merge.start) && from.contains(merge.end));
    merges.retain(|merge| !merge.overlaps(&over));
    merges.extend(along.iter().map(|merge| CellRange::new(moved(merge.start), moved(merge.end))));
    merges.sort_by_key(|range| (range.start.row, range.start.col));
    if on(draft, id) != merges {
        write(draft, id, &merges);
    }
}
