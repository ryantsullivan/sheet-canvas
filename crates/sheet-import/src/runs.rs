//! Puts formulas that were filled across a range back into one line, as the workbook files have them.

use std::collections::{BTreeMap, BTreeSet};

use sheet_model::cells::{CellLine, Content, Fill};
use sheet_model::formula::shift;
use sheet_model::{CellPos, MAX_COLS, MAX_ROWS};

/// Finds the runs of a sheet, from its first cell on. Cells in `alone` keep a line of their own.
pub fn fill(cells: &mut BTreeMap<CellPos, CellLine>, alone: &BTreeSet<CellPos>) {
    let starts: Vec<CellPos> = cells.keys().copied().collect();
    let mut runs: Vec<(CellPos, Fill)> = Vec::new();
    // The runs that a cell further down can still be in, by the columns they cover.
    let mut open: Vec<(CellPos, Fill)> = Vec::new();
    for at in starts {
        open.retain(|(from, fill)| from.row + fill.rows > at.row);
        if open.iter().any(|(from, fill)| fill.range(*from).contains(at)) || alone.contains(&at) {
            continue;
        }
        let line = &cells[&at];
        if !matches!(line.content, Content::Formula(_) | Content::Blank) {
            continue;
        }
        let same = |row: u32, col: u32| {
            let to = CellPos::new(row, col);
            if row > MAX_ROWS || col > MAX_COLS || alone.contains(&to) {
                return false;
            }
            if open.iter().any(|(from, fill)| fill.range(*from).contains(to)) {
                return false;
            }
            cells.get(&to).is_some_and(|other| is_same(line, other, row - at.row, col - at.col))
        };
        let across = (at.col..).take_while(|col| same(at.row, *col)).count() as u32;
        let down = (at.row..).take_while(|row| same(*row, at.col)).count() as u32;
        // The longer side first, then as many of the lines beside it as are the same all along.
        let (rows, cols) = if across >= down {
            let whole = |row: &u32| (at.col..at.col + across).all(|col| same(*row, col));
            (1 + (at.row + 1..).take_while(whole).count() as u32, across)
        } else {
            let whole = |col: &u32| (at.row..at.row + down).all(|row| same(row, *col));
            (down, 1 + (at.col + 1..).take_while(whole).count() as u32)
        };
        if rows * cols > 1 {
            open.push((at, Fill { rows, cols }));
            runs.push((at, Fill { rows, cols }));
        }
    }
    for (at, fill) in runs {
        for pos in fill.range(at).cells().filter(|pos| *pos != at) {
            cells.remove(&pos);
        }
        if let Some(line) = cells.get_mut(&at) {
            line.fill = Some(fill);
        }
    }
}

fn is_same(line: &CellLine, other: &CellLine, rows: u32, cols: u32) -> bool {
    let looks_same = (line.role, &line.format, &line.style, &line.link)
        == (other.role, &other.format, &other.style, &other.link);
    looks_same
        && match (&line.content, &other.content) {
            (Content::Blank, Content::Blank) => true,
            (Content::Formula(from), Content::Formula(to)) => {
                rows == 0 && cols == 0 || shift(from, rows.into(), cols.into()) == *to
            }
            _ => false,
        }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filled(lines: &[(&str, &str)], alone: &[&str]) -> Vec<String> {
        let content = |text: &str| match text {
            "" => Content::Blank,
            text => Content::Formula(text.into()),
        };
        let line = |(at, text): &(&str, &str)| (at.parse().unwrap(), CellLine::new(content(text)));
        let mut cells: BTreeMap<CellPos, CellLine> = lines.iter().map(line).collect();
        fill(&mut cells, &alone.iter().map(|at| at.parse().unwrap()).collect());
        cells.iter().map(|(at, line)| line.text(*at)).collect()
    }

    #[test]
    fn a_block_of_copies_is_one_line() {
        let block =
            [("B2", "=A2*$A$1"), ("C2", "=B2*$A$1"), ("B3", "=A3*$A$1"), ("C3", "=B3*$A$1")];
        assert_eq!(filled(&block, &[]), ["B2   =A2*$A$1  fill:B2:C3"]);
        assert_eq!(filled(&block, &["C3"]).len(), 3);
        // One that differs ends the run, and what is left starts others.
        let odd = [("B2", "=A2"), ("B3", "=A3"), ("B4", "=A4+1"), ("B5", "=A5"), ("B6", "=A6")];
        let lines = ["B2   =A2  fill:B2:B3", "B4   =A4+1", "B5   =A5  fill:B5:B6"];
        assert_eq!(filled(&odd, &[]), lines);
        assert_eq!(filled(&[("A1", ""), ("B1", ""), ("D1", "")], &[]).len(), 2);
    }
}
