//! Which rows of one sheet are which rows of another, so that a row added in the middle is one change
//! and not a change to every cell below it.

/// What two lines have in common is looked for among at most this many, on each side.
const MOST: usize = 1500;
/// What it costs to say that a line was added or removed. Two lines with nothing in common cost 1, so
/// that takes the place of one added and one removed.
const GAP: f32 = 0.6;

/// What a row or a column holds, in an order of its own: what is compared of it.
pub type Line = Vec<u64>;

/// Lines that are only in one of the two, by their number from 1, and how many.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shift {
    pub removed: Vec<(u32, u32)>,
    pub added: Vec<(u32, u32)>,
}

/// How much two lines share, from 0 to 1. Both are sorted.
pub fn alike(a: &Line, b: &Line) -> f32 {
    if a == b {
        return 1.0;
    }
    let (mut i, mut j, mut same) = (0, 0, 0);
    while i < a.len() && j < b.len() {
        match a[i].cmp(&b[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => (i, j, same) = (i + 1, j + 1, same + 1),
        }
    }
    same as f32 / a.len().max(b.len()) as f32
}

/// Finds the lines that were added and removed between two sheets, or nothing when they differ too
/// much to tell. Lines that came after the last one or went at the end moved nothing, so they do not
/// count.
pub fn align(old: &[Line], new: &[Line]) -> Option<Shift> {
    let first = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let (a, b) = (&old[first..], &new[first..]);
    let last = a.iter().rev().zip(b.iter().rev()).take_while(|(a, b)| a == b).count();
    let (a, b) = (&a[..a.len() - last], &b[..b.len() - last]);
    // As many as there were is what editing in place leaves, and so is sorting.
    if a.len() == b.len() || last == 0 && (a.is_empty() || b.is_empty()) {
        return Some(Shift::default());
    }
    if a.len() > MOST || b.len() > MOST {
        return None;
    }
    // The least cost of making the first `i` lines of one into the first `j` of the other.
    let width = b.len() + 1;
    let mut cost = vec![0f32; (a.len() + 1) * width];
    for i in 0..=a.len() {
        for j in 0..=b.len() {
            let mut best = if i + j == 0 { 0.0 } else { f32::INFINITY };
            if i > 0 {
                best = best.min(cost[(i - 1) * width + j] + GAP);
            }
            if j > 0 {
                best = best.min(cost[i * width + j - 1] + GAP);
            }
            if i > 0 && j > 0 {
                best = best.min(cost[(i - 1) * width + j - 1] + 1.0 - alike(&a[i - 1], &b[j - 1]));
            }
            cost[i * width + j] = best;
        }
    }
    let (mut i, mut j) = (a.len(), b.len());
    let (mut removed, mut added) = (Vec::new(), Vec::new());
    while i + j > 0 {
        let here = cost[i * width + j];
        let is_pair = i > 0
            && j > 0
            && here == cost[(i - 1) * width + j - 1] + 1.0 - alike(&a[i - 1], &b[j - 1]);
        if is_pair {
            (i, j) = (i - 1, j - 1);
        } else if j > 0 && here == cost[i * width + j - 1] + GAP {
            j -= 1;
            // Past the last of the old lines there is nothing to move.
            if last > 0 || i < a.len() {
                added.push((first + j + 1) as u32);
            }
        } else {
            i -= 1;
            // And nothing moves when the last ones are cleared.
            if last > 0 || j < b.len() {
                removed.push((first + i + 1) as u32);
            }
        }
    }
    Some(Shift { removed: runs(removed), added: runs(added) })
}

/// Numbers from high to low as runs from low to high.
fn runs(numbers: Vec<u32>) -> Vec<(u32, u32)> {
    let mut out: Vec<(u32, u32)> = Vec::new();
    for n in numbers.into_iter().rev() {
        match out.last_mut() {
            Some((start, count)) if *start + *count == n => *count += 1,
            _ => out.push((n, 1)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> Vec<Line> {
        let line = |word: &str| word.bytes().map(u64::from).collect::<Line>();
        text.split(' ').map(line).collect()
    }

    fn shift(old: &str, new: &str) -> Shift {
        align(&lines(old), &lines(new)).unwrap()
    }

    #[test]
    fn lines_in_the_middle_are_told_from_edits() {
        let added = |at, n| Shift { added: vec![(at, n)], ..Shift::default() };
        assert_eq!(shift("ab cd ef", "ab xy cd ef"), added(2, 1));
        assert_eq!(shift("ab cd ef", "ab xy zz cd ef"), added(2, 2));
        // One was added, and the one after it was edited.
        assert_eq!(shift("abc def ghi", "abc xyz dey ghi"), added(2, 1));
        assert_eq!(shift("ab cd ef", "ab ef"), Shift { removed: vec![(2, 1)], added: vec![] });
        // Edited or sorted, or more at the end: every line is where it was.
        assert_eq!(shift("ab cd ef", "ab xd ef"), Shift::default());
        assert_eq!(shift("ab cd ef", "ef cd ab"), Shift::default());
        assert_eq!(shift("ab cd", "ab cd ef gh"), Shift::default());
        assert_eq!(shift("ab cd ef gh", "ab cd"), Shift::default());
        assert_eq!(shift("abc def gh ij", "abc dex"), Shift::default());
        assert_eq!(shift("abc def", "abc dex gh ij"), Shift::default());
    }
}
