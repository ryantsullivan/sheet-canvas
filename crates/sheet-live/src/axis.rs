//! Where a sheet's rows and columns are, by their hidden ids.
//!
//! A sheet's list of ids is usually short or empty: a place past its end has the id it would get if
//! the list were made that long (`Ids::next`). So typing far below the last row changes no list, and
//! two writers who do it at once agree on the ids.

use std::collections::{HashMap, HashSet};

use sheet_model::ids::Ids;

#[derive(Clone, Debug)]
pub struct Axis {
    ids: Ids,
    list: Vec<String>,
    places: HashMap<String, u32>,
    prefix: char,
}

impl Axis {
    pub fn new(prefix: char, ids: &Ids) -> Self {
        let ids = ids.trimmed();
        let list: Vec<String> = ids.iter().collect();
        let places = list.iter().cloned().zip(1..).collect();
        Self { ids, list, places, prefix }
    }

    /// The list, as short as it can be.
    pub fn ids(&self) -> &Ids {
        &self.ids
    }

    /// The id of a one-based row or column.
    pub fn id(&self, at: u32) -> String {
        match self.list.get(at as usize - 1) {
            Some(id) => id.clone(),
            None => {
                let past = u64::from(at) - self.list.len() as u64 - 1;
                format!("{}{}", self.prefix, self.ids.next() + past)
            }
        }
    }

    /// Whether an id is in the list, and not only one that a place past its end would have.
    pub fn lists(&self, id: &str) -> bool {
        self.places.contains_key(id)
    }

    /// The row or column that has an id now, or none when it is gone.
    pub fn place(&self, id: &str) -> Option<u32> {
        if let Some(place) = self.places.get(id) {
            return Some(*place);
        }
        let digits = id.strip_prefix(self.prefix)?;
        if digits.starts_with('0') || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let past = digits.parse::<u64>().ok()?.checked_sub(self.ids.next())?;
        u32::try_from(self.list.len() as u64 + past + 1).ok()
    }
}

/// Brings two changed copies of a list together: the disk's order, without what the document took
/// out and with what it put in, each after the row it stood below. Ids whose number is one of `fresh`
/// were first used on disk, so the document never took them out.
pub fn merge(
    prefix: char,
    most: u32,
    base: &Ids,
    doc: &Ids,
    disk: &Ids,
    fresh: std::ops::Range<u64>,
) -> Ids {
    if disk == base || doc == disk {
        return doc.clone();
    }
    if doc == base {
        return disk.clone();
    }
    // Each long enough to list every id that any of the three has, so that an id missing from one was
    // taken out there.
    let next = [base, doc, disk].map(Ids::next).into_iter().max().unwrap_or(1);
    let long = |ids: &Ids| {
        let mut ids = ids.clone();
        let more = next.saturating_sub(ids.next()).min(u64::from(most)) as u32;
        ids.extend_to((ids.len() as u32).saturating_add(more).min(most));
        ids.iter().collect::<Vec<_>>()
    };
    let (was, ours, theirs) = (long(base), long(doc), long(disk));
    let set = |ids: &[String]| ids.iter().cloned().collect::<HashSet<_>>();
    let (was_set, ours_set) = (set(&was), set(&ours));
    let is_fresh = |id: &String| id[1..].parse().is_ok_and(|n: u64| fresh.contains(&n));
    let stays = |id: &String| ours_set.contains(id) || !was_set.contains(id) || is_fresh(id);
    let mut out: Vec<String> = theirs.into_iter().filter(stays).collect();
    let mut kept = set(&out);
    for (i, id) in ours.iter().enumerate() {
        if !was_set.contains(id) && !kept.contains(id) {
            // Below the closest row above it that is still there.
            let above = ours[..i].iter().rev().find(|above| kept.contains(*above));
            let at = above.and_then(|a| out.iter().position(|o| o == a)).map_or(0, |i| i + 1);
            out.insert(at, id.clone());
            kept.insert(id.clone());
        }
    }
    Ids::parse(prefix, &format!("{} next={prefix}{next}", out.join(" ")), most).0.trimmed()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(text: &str) -> Ids {
        Ids::parse('r', text, 1000).0.trimmed()
    }

    fn merged(base: &Ids, doc: &Ids, disk: &Ids) -> Ids {
        merge('r', 1000, base, doc, disk, 0..0)
    }

    #[test]
    fn places_past_the_list_have_ids_too() {
        let axis = Axis::new('r', &ids("r1..r4 rk3x9 r5..r9"));
        for (at, id) in [(1, "r1"), (5, "rk3x9"), (6, "r5"), (10, "r9"), (200, "r199")] {
            assert_eq!(axis.id(at), id);
            assert_eq!(axis.place(id), Some(at));
        }
        let gap = Axis::new('r', &ids("r1..r3 next=r6"));
        assert_eq!((gap.id(4), gap.place("r4"), gap.place("r6")), ("r6".into(), None, Some(4)));
        assert_eq!((gap.place("r07"), gap.place("c7"), gap.place("rzz")), (None, None, None));
    }

    #[test]
    fn rows_put_in_on_both_sides_are_all_kept() {
        let all = merged(&ids(""), &ids("r1..r2 raa r3 r5..r6 next=r7"), &ids("r1 rbb r2..r6"));
        // `r5` and `r6` come next anyway, so the list stops before them.
        assert_eq!(all.to_string(), "r1 rbb r2 raa r3 next=r5");
        assert_eq!(merged(&ids(""), &ids("raa"), &ids("")), ids("raa"));
        assert_eq!(merged(&ids(""), &ids(""), &ids("raa")), ids("raa"));
    }

    #[test]
    fn a_row_is_lost_only_when_somebody_took_it_out() {
        for (base, doc, disk, expected) in [
            ("", "r1 raa", "next=r2", "raa next=r2"),
            ("", "r1..r9 raa", "r1 r3..r10", "r1 r3..r9 raa"),
            ("", "r1 next=r3", "rbb", "rbb r1 next=r3"),
            ("", "r1..r5 raa", "r1..r4 r6..r9", "r1..r4 raa next=r6"),
        ] {
            let merged_ids = merged(&ids(base), &ids(doc), &ids(disk));
            assert_eq!(merged_ids.to_string(), expected, "{doc} | {disk}");
        }
    }
}
