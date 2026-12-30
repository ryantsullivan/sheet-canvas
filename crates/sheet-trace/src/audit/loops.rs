//! Cells that depend on themselves.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};

use sheet_model::ErrorCode;
use sheet_model::calc::{CellRef, RangeRef};

use super::Audit;
use crate::cause;
use crate::graph::whole;
use crate::model::{reach, rectangles};

/// How many links between cells are looked at.
const MOST_LINKS: usize = 3_000_000;
/// How many loops that cannot be followed are told.
const MOST_UNSEEN: usize = 20;
/// How many cells of a loop are named.
const NAMED: usize = 6;

impl Audit<'_, '_> {
    pub(super) fn loops(&mut self) {
        let rule = "circular-reference";
        if !self.runs(rule) {
            return;
        }
        // Everything after a loop shows the same error, so only the loop itself is worth telling.
        let formulas = self.model.graph.formulas().map(|(at, _)| at);
        let marked: BTreeSet<CellRef> = formulas
            .filter(|at| cause::error(self.model, *at) == Some(ErrorCode::Circular))
            .collect();
        if marked.is_empty() {
            return;
        }
        let mut links_left = MOST_LINKS;
        let mut links: HashMap<CellRef, Vec<CellRef>> = HashMap::new();
        for &at in &marked {
            let reads = &self.model.graph.formula(at).expect("it has a formula").reads;
            let reads = reads.iter().filter(|read| !read.place_only);
            let found: Vec<CellRef> = reads
                .flat_map(|read| self.model.graph.filled(read.range))
                .take(links_left)
                .inspect(|_| links_left -= 1)
                .filter(|cell| marked.contains(cell))
                .collect();
            links.insert(at, found);
        }
        let mut explained: HashSet<CellRef> = HashSet::new();
        let mut unseen = 0;
        for group in circles(&marked, &links) {
            let path = shortest(&group, &links);
            let address = |at: &CellRef| self.model.graph.cell_address(*at);
            let mut named: Vec<String> = path.iter().take(NAMED).map(address).collect();
            if path.len() > NAMED {
                named.push(format!("{} more", path.len() - NAMED));
            }
            named.push(address(&path[0]));
            let message = format!(
                "It depends on itself: {}. Take one of these references out, or read the value of the period before.",
                named.join(" reads ")
            );
            let cells = group.iter().map(|&cell| (cell, self.pattern(cell)));
            let mut ranges = rectangles(cells);
            let holds = |r: &RangeRef| r.sheet == path[0].sheet && r.range.contains(path[0].cell);
            ranges.sort_by_key(|range| !holds(range));
            self.add_all(rule, ranges, message);
            explained.extend(self.behind(group, &marked));
        }
        // Loops through cells that a formula picks as it runs, or too large to follow.
        for at in marked.iter().take(MOST_UNSEEN * 1_000) {
            if unseen == MOST_UNSEEN {
                break;
            }
            if explained.contains(at) {
                continue;
            }
            unseen += 1;
            let message = "It depends on itself, or on a cell that does, through cells that formulas pick as they calculate or through too many to follow.";
            self.add(rule, whole(*at), message.into());
            explained.extend(self.behind(BTreeSet::from([*at]), &marked));
        }
    }

    /// Some cells and the marked ones that show the error because of them.
    fn behind(&self, cells: BTreeSet<CellRef>, marked: &BTreeSet<CellRef>) -> Vec<CellRef> {
        let from: Vec<CellRef> = cells.into_iter().collect();
        reach(&from, marked.len(), |cell, next| {
            self.model.used_by(cell).into_iter().filter(|at| marked.contains(at)).for_each(next);
        })
        .0
    }
}

/// The groups of cells that all depend on each other, by Tarjan's algorithm without recursion.
fn circles(
    cells: &BTreeSet<CellRef>,
    links: &HashMap<CellRef, Vec<CellRef>>,
) -> Vec<BTreeSet<CellRef>> {
    struct State {
        order: usize,
        low: usize,
        open: bool,
    }
    let mut out = Vec::new();
    let mut states: HashMap<CellRef, State> = HashMap::new();
    let mut open: Vec<CellRef> = Vec::new();
    for &root in cells {
        if states.contains_key(&root) {
            continue;
        }
        let mut path: Vec<(CellRef, usize)> = vec![(root, 0)];
        while let Some((at, next)) = path.last_mut() {
            let at = *at;
            if *next == 0 {
                let order = states.len();
                states.insert(at, State { order, low: order, open: true });
                open.push(at);
            }
            let to = links[&at].get(*next).copied();
            *next += 1;
            match to {
                Some(to) => match states.get(&to) {
                    None => path.push((to, 0)),
                    Some(State { order, open: true, .. }) => {
                        let order = *order;
                        let state = states.get_mut(&at).expect("it was just put in");
                        state.low = state.low.min(order);
                    }
                    Some(_) => {}
                },
                None => {
                    path.pop();
                    let (order, low) = (states[&at].order, states[&at].low);
                    if let Some((above, _)) = path.last() {
                        let above = states.get_mut(above).expect("it is on the path");
                        above.low = above.low.min(low);
                    }
                    if order == low {
                        let from = open.iter().rposition(|cell| *cell == at).expect("it is open");
                        let group: BTreeSet<CellRef> = open.drain(from..).collect();
                        for cell in &group {
                            states.get_mut(cell).expect("it was visited").open = false;
                        }
                        if group.len() > 1 || links[&at].contains(&at) {
                            out.push(group);
                        }
                    }
                }
            }
        }
    }
    out.sort_by_key(|group| group.first().copied());
    out
}

/// The shortest way from the first cell of a group back to itself, the cell once.
fn shortest(group: &BTreeSet<CellRef>, links: &HashMap<CellRef, Vec<CellRef>>) -> Vec<CellRef> {
    let start = *group.first().expect("a group holds a cell");
    let mut from: HashMap<CellRef, CellRef> = HashMap::new();
    let mut seen = HashSet::from([start]);
    let mut queue = VecDeque::from([start]);
    while let Some(at) = queue.pop_front() {
        for &to in links[&at].iter().filter(|to| group.contains(to)) {
            if to == start {
                let mut path = vec![at];
                while let Some(before) = from.get(path.last().expect("it has a cell")) {
                    path.push(*before);
                }
                path.reverse();
                return path;
            }
            if seen.insert(to) {
                from.insert(to, at);
                queue.push_back(to);
            }
        }
    }
    vec![start]
}
