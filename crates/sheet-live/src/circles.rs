//! Pivots that read what they feed. Which ones do is found from the formulas and not from the values,
//! so everyone who has the workbook open finds the same ones, whatever it showed before.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use sheet_model::calc::{CalcBook, CalcSheet, CellInput, CellRef, RangeRef};
use sheet_model::{CellPos, CellRange};
use sheet_trace::graph::Graph;
use sheet_trace::parse::Kind;

use crate::session::Session;

/// A block and what it depends on.
pub(crate) struct Node {
    /// In lowercase.
    pub name: String,
    /// The cells its result may fill, however long it gets.
    pub sheet: u32,
    pub room: Vec<CellRange>,
    /// The cells it reads.
    pub reads: Vec<RangeRef>,
}

/// The rows of the formulas in each column. A row is taken out once its formula was followed.
type Rows = BTreeMap<(u32, u32), BTreeSet<u32>>;

/// Ranges of at most this many cells are looked at cell by cell.
const FEW: u64 = 1_000;

/// The places in the list of those that have no one result.
#[derive(Default)]
pub(crate) struct Found {
    /// They depend on themselves.
    pub circles: BTreeSet<usize>,
    /// They read, directly or not, what is another number at each calculation.
    pub moving: BTreeSet<usize>,
}

/// Functions with another value at each calculation. TODAY keeps its own for a day.
const MOVING: [&str; 4] = ["RAND", "RANDBETWEEN", "RANDARRAY", "NOW"];

pub(crate) fn find(session: &Session, nodes: &[Node]) -> Found {
    if nodes.iter().all(|node| node.reads.is_empty()) {
        return Found::default();
    }
    let sheets = session
        .order()
        .iter()
        .map(|id| CalcSheet { name: session.sheet_name(id).to_string(), ..CalcSheet::default() });
    let graph = Graph::build(&CalcBook {
        sheets: sheets.collect(),
        names: session.calc_names(),
        tables: session.own_calc_tables(),
        timezone: None,
    });
    let mut formulas = Rows::new();
    for (sheet, id) in (0..).zip(session.order()) {
        for (pos, line) in session.cells(id) {
            if matches!(line.content.input(), CellInput::Formula { .. }) {
                formulas.entry((sheet, pos.col)).or_default().insert(pos.row);
            }
        }
    }
    let names = session.names().into_iter().filter(|name| moves(&name.refers));
    let names: BTreeSet<String> = names.map(|name| name.name.to_lowercase()).collect();
    let direct: Vec<(BTreeSet<usize>, bool)> = nodes
        .iter()
        .map(|node| follow(session, &graph, formulas.clone(), node, nodes, &names))
        .collect();
    let mut found = Found::default();
    for start in 0..nodes.len() {
        let (mut seen, mut next) = (BTreeSet::new(), vec![start]);
        while let Some(at) = next.pop() {
            next.extend(direct[at].0.iter().filter(|to| seen.insert(**to)));
        }
        if seen.contains(&start) {
            found.circles.insert(start);
        } else if direct[start].1 || seen.iter().any(|at| direct[*at].1) {
            found.moving.insert(start);
        }
    }
    found
}

/// Whether a formula uses one of [`MOVING`].
fn moves(formula: &str) -> bool {
    // Looked for in the text first, since nearly no formula has one.
    let text = formula.to_ascii_uppercase();
    if !text.contains("RAND") && !text.contains("NOW") {
        return false;
    }
    let mut found = false;
    if let Ok(expr) = sheet_trace::parse(formula) {
        expr.each(&mut |part| {
            found |=
                matches!(&part.kind, Kind::Call { name, .. } if MOVING.contains(&name.as_str()));
        });
    }
    found
}

/// Whether a formula uses one of some defined names.
fn uses(formula: &str, names: &BTreeSet<String>) -> bool {
    let mut found = false;
    if !names.is_empty()
        && let Ok(expr) = sheet_trace::parse(formula)
    {
        expr.each(&mut |part| {
            found |= matches!(&part.kind, Kind::Name { name, .. } if names.contains(&name.to_lowercase()));
        });
    }
    found
}

/// The blocks that one reads, directly or through formulas, and whether a formula on the way moves.
fn follow(
    session: &Session,
    graph: &Graph,
    mut formulas: Rows,
    node: &Node,
    nodes: &[Node],
    names: &BTreeSet<String>,
) -> (BTreeSet<usize>, bool) {
    let (mut found, mut moving) = (BTreeSet::new(), false);
    let mut seen: HashSet<RangeRef> = HashSet::new();
    let mut next = node.reads.clone();
    while let Some(read) = next.pop() {
        if !seen.insert(read) {
            continue;
        }
        for (at, other) in nodes.iter().enumerate() {
            if !found.contains(&at)
                && other.sheet == read.sheet
                && reaches(session, read, &other.room)
            {
                found.insert(at);
            }
        }
        let CellRange { start, end } = read.range;
        let Some(id) = session.order().get(read.sheet as usize) else { continue };
        // What a formula fills beside itself comes from that formula.
        let last = session
            .spills(id, read.range)
            .reduce(|a, b| CellPos::new(a.row.max(b.row), a.col.max(b.col)));
        if let Some(last) = last {
            let fills = |at: CellPos| {
                let beside = [CellPos::new(at.row + 1, at.col), CellPos::new(at.row, at.col + 1)];
                beside.iter().any(|pos| session.spills(id, CellRange::cell(*pos)).next().is_some())
            };
            for (&(_, col), rows) in formulas.range((read.sheet, 1)..=(read.sheet, last.col)) {
                let above = rows.range(..=last.row).map(|row| CellPos::new(*row, col));
                let above = above.filter(|at| !read.range.contains(*at) && fills(*at));
                next.extend(
                    above.map(|at| RangeRef { sheet: read.sheet, range: CellRange::cell(at) }),
                );
            }
        }
        for (&(_, col), rows) in formulas.range_mut((read.sheet, start.col)..=(read.sheet, end.col))
        {
            let here: Vec<u32> = rows.range(start.row..=end.row).copied().collect();
            for row in here {
                rows.remove(&row);
                let cell = CellPos::new(row, col);
                let Some(CellInput::Formula { formula }) =
                    session.cells(id).get(&cell).map(|line| line.content.input())
                else {
                    continue;
                };
                moving |= moves(&formula) || uses(&formula, names);
                let formula = graph.read(&formula, CellRef { sheet: read.sheet, cell });
                let reads = formula.reads.iter().filter(|read| !read.place_only);
                next.extend(reads.map(|read| read.range));
                // The table that a block makes is not one of the workbook's own.
                for name in formula.unknown.iter().map(|name| name.to_lowercase()) {
                    found.extend(nodes.iter().position(|other| other.name == name));
                }
            }
        }
    }
    (found, moving)
}

/// Whether a range has cells that a block may fill. It never fills one that holds something else.
fn reaches(session: &Session, read: RangeRef, room: &[CellRange]) -> bool {
    room.iter().filter(|part| part.overlaps(&read.range)).any(|part| meets(session, read, *part))
}

fn meets(session: &Session, read: RangeRef, b: CellRange) -> bool {
    let a = read.range;
    let start = CellPos::new(a.start.row.max(b.start.row), a.start.col.max(b.start.col));
    let end = CellPos::new(a.end.row.min(b.end.row), a.end.col.min(b.end.col));
    let shared = CellRange { start, end };
    if u64::from(shared.rows()) * u64::from(shared.cols()) > FEW {
        return true;
    }
    let Some(id) = session.order().get(read.sheet as usize) else { return false };
    let mut cells = (start.row..=end.row)
        .flat_map(|row| (start.col..=end.col).map(move |col| CellPos::new(row, col)));
    cells.any(|pos| session.typed_in(id, CellRange::cell(pos)).is_none())
}
