//! Changing cells without breaking the fill runs around them.
//!
//! A run is one line that stands for many cells, so an edit to some of them has to leave the others
//! as they were. Every operation here keeps two promises: cells outside the edit keep their content
//! and their look, and no two runs overlap.

use std::collections::BTreeSet;

use crate::cells::{CellLine, Cells, Content, Fill, Note, SheetCells};
use crate::formula::shift;
use crate::style::{CellStyle, Role};
use crate::{CellPos, CellRange, ErrorCode};

/// A change to how cells look. Each field is left alone (`None`), cleared (`Some(None)`) or set.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Look {
    pub role: Option<Option<Role>>,
    pub format: Option<Option<String>>,
    pub style: Option<Option<String>>,
    pub link: Option<Option<String>>,
    /// Formatting for the whole cell, for which its words give up what they have of the same kind.
    pub over: Option<CellStyle>,
    /// Whether words stop leading anywhere by themselves, as the whole cell says where it leads.
    pub unlink: bool,
}

impl Look {
    pub fn apply(&self, line: &mut CellLine) {
        if let Some(role) = self.role {
            line.role = role;
        }
        if let Some(format) = &self.format {
            line.format.clone_from(format);
        }
        if let Some(style) = &self.style {
            line.style.clone_from(style);
        }
        if let Some(link) = &self.link {
            line.link.clone_from(link);
        }
        if let Content::Text(words) = &mut line.content {
            if let Some(over) = &self.over {
                words.yield_to(over);
            }
            if self.unlink {
                words.unlink();
            }
        }
    }
}

/// A line with nothing in it and no look, which is the same as no line.
fn is_empty(line: &CellLine) -> bool {
    line.content == Content::Blank
        && line.role.is_none()
        && line.format.is_none()
        && line.style.is_none()
        && line.link.is_none()
        && line.other.is_empty()
}

/// The cells a line stands for.
fn covers(pos: CellPos, line: &CellLine) -> CellRange {
    line.fill.map_or(CellRange::cell(pos), |fill| fill.range(pos))
}

fn overlap(a: CellRange, b: CellRange) -> Option<CellRange> {
    a.overlaps(&b).then(|| CellRange {
        start: CellPos::new(a.start.row.max(b.start.row), a.start.col.max(b.start.col)),
        end: CellPos::new(a.end.row.min(b.end.row), a.end.col.min(b.end.col)),
    })
}

/// The `fill` of a line that covers a range: none for a single cell.
fn filled(range: CellRange) -> Option<Fill> {
    (range.start != range.end).then(|| Fill { rows: range.rows(), cols: range.cols() })
}

/// What is left of `whole` without `hole`, as up to four rectangles that do not overlap.
fn without(whole: CellRange, hole: CellRange) -> Vec<CellRange> {
    let Some(hole) = overlap(whole, hole) else { return vec![whole] };
    let (a, b, x, y) = (whole.start, whole.end, hole.start, hole.end);
    let mut out = Vec::new();
    let mut add = |top, left, bottom, right| {
        out.push(CellRange { start: CellPos::new(top, left), end: CellPos::new(bottom, right) });
    };
    if a.row < x.row {
        add(a.row, a.col, x.row - 1, b.col);
    }
    if a.col < x.col {
        add(x.row, a.col, y.row, x.col - 1);
    }
    if y.col < b.col {
        add(x.row, y.col + 1, y.row, b.col);
    }
    if y.row < b.row {
        add(y.row + 1, a.col, b.row, b.col);
    }
    out
}

/// A run's line as it reads at one of its cells.
fn seen_from(start: CellPos, line: &CellLine, pos: CellPos) -> CellLine {
    let mut out = CellLine { fill: None, ..line.clone() };
    if let Content::Formula(formula) = &line.content {
        let rows = i64::from(pos.row) - i64::from(start.row);
        let cols = i64::from(pos.col) - i64::from(start.col);
        out.content = Content::Formula(shift(formula, rows, cols));
    }
    out
}

/// What is left of `whole` without any of the holes.
fn around(whole: CellRange, holes: &[CellRange]) -> Vec<CellRange> {
    holes.iter().fold(vec![whole], |parts, hole| {
        parts.into_iter().flat_map(|part| without(part, *hole)).collect()
    })
}

/// Cuts ranges out of a sheet. See [`SheetCells::cutter`].
pub struct Cutter<'a> {
    sheet: &'a SheetCells,
    /// Every run, by where it starts.
    runs: Vec<(CellPos, CellRange)>,
    broken: Vec<CellPos>,
}

impl Cutter<'_> {
    /// The parts of a run that show inside a range. See [`SheetCells::shown`].
    fn shown(&self, run: usize, range: CellRange) -> Vec<CellRange> {
        let Some(part) = overlap(self.runs[run].1, range) else { return Vec::new() };
        let later = self.runs[run + 1..].iter().map(|(_, later)| *later);
        // Where a line that does read came first, that one counts.
        let broken = self.broken.iter().filter(|pos| !self.sheet.cells.contains_key(pos));
        let holes = later.chain(broken.map(|pos| CellRange::cell(*pos)));
        around(part, &holes.filter(|hole| hole.overlaps(&part)).collect::<Vec<_>>())
    }

    /// Whether a range has a cell whose line could not be read.
    pub fn is_broken(&self, range: CellRange) -> bool {
        self.broken.iter().any(|pos| range.contains(*pos))
    }

    /// As [`SheetCells::cut`].
    pub fn cut(&self, range: CellRange) -> Cells {
        let mut out = SheetCells::new("");
        let own = self.sheet.cells.range(range.start..=range.end);
        let own = own.filter(|(pos, line)| line.fill.is_none() && range.contains(**pos));
        out.cells.extend(own.map(|(pos, line)| (*pos, line.clone())));
        for (n, (start, _)) in self.runs.iter().enumerate() {
            for part in self.shown(n, range) {
                out.lay(*start, &self.sheet.cells[start], part);
            }
        }
        out.drop_bare(&[range]);
        out.cells
    }
}

/// Puts cells into one range. See [`SheetCells::writer`].
pub struct Writer<'a> {
    cells: &'a mut SheetCells,
    /// No run reaches into the range.
    plain: bool,
    /// Where a line could not be read.
    broken: BTreeSet<CellPos>,
}

impl Writer<'_> {
    /// Whether the cell has a line of its own or nothing.
    fn quick(&self, pos: CellPos) -> bool {
        self.plain && !self.broken.contains(&pos)
    }

    /// As [`SheetCells::at`].
    pub fn at(&self, pos: CellPos) -> Option<CellLine> {
        if self.quick(pos) { self.cells.cells.get(&pos).cloned() } else { self.cells.at(pos) }
    }

    /// As [`SheetCells::put`].
    pub fn put(&mut self, pos: CellPos, cell: CellLine) {
        if !self.quick(pos) {
            self.cells.put(pos, Some(cell));
        } else if is_empty(&cell) {
            self.cells.cells.remove(&pos);
        } else {
            self.cells.cells.insert(pos, cell);
        }
    }
}

impl SheetCells {
    /// The runs that reach into a range. The one that wins where two overlap comes last.
    fn runs_in(&self, range: CellRange) -> Vec<(CellPos, CellRange)> {
        self.cells
            .sought(..=range.end)
            .map(|(pos, line)| (*pos, covers(*pos, line)))
            .filter(|(_, run)| run.overlaps(&range))
            .collect()
    }

    /// One cell as it stands: its own line, or what a run puts there. Never has a `fill`.
    pub fn at(&self, pos: CellPos) -> Option<CellLine> {
        if let Some(line) = self.cells.get(&pos) {
            return Some(CellLine { fill: None, ..line.clone() });
        }
        if self.broken().iter().any(|(broken, _)| *broken == pos) {
            return Some(CellLine::new(Content::Error(ErrorCode::Unreadable)));
        }
        let (start, _) = self.runs_in(CellRange::cell(pos)).pop()?;
        Some(seen_from(start, &self.cells[&start], pos))
    }

    /// The smallest range from `A1`'s side that holds every cell, or none for an empty sheet.
    pub fn used(&self) -> Option<CellRange> {
        self.cells.iter().map(|(pos, line)| covers(*pos, line)).reduce(|a, b| CellRange {
            start: CellPos::new(a.start.row.min(b.start.row), a.start.col.min(b.start.col)),
            end: CellPos::new(a.end.row.max(b.end.row), a.end.col.max(b.end.col)),
        })
    }

    /// The parts of a run that show: a run that starts later wins where two overlap, and a cell whose
    /// line could not be read shows an error over any run.
    fn shown(&self, start: CellPos, run: CellRange) -> Vec<CellRange> {
        let later = self.cells.sought(start..=run.end).filter(|(pos, _)| **pos != start);
        let runs = later.map(|(pos, line)| covers(*pos, line));
        // Where a line that does read came first, that one counts.
        let broken = self.broken().into_iter().map(|(pos, _)| pos);
        let broken = broken.filter(|pos| !self.cells.contains_key(pos)).map(CellRange::cell);
        around(run, &runs.chain(broken).filter(|hole| hole.overlaps(&run)).collect::<Vec<_>>())
    }

    /// Takes a run out and gives the parts of it that showed.
    pub fn lift(&mut self, start: CellPos) -> Vec<CellRange> {
        let Some(line) = self.cells.get(&start) else { return Vec::new() };
        let parts = self.shown(start, covers(start, line));
        self.cells.remove(&start);
        parts
    }

    /// A range without the cells whose line could not be read.
    pub fn readable(&self, range: CellRange) -> Vec<CellRange> {
        let mut parts = vec![range];
        for (broken, _) in self.broken() {
            let hole = CellRange::cell(broken);
            parts = parts.into_iter().flat_map(|part| without(part, hole)).collect();
        }
        parts
    }

    /// Puts a line with the formula that `reads` gives for each cell over a range, in as few runs as
    /// say the same. Cells that have a line of their own keep it.
    pub fn lay_formulas(
        &mut self,
        line: &CellLine,
        over: CellRange,
        reads: impl Fn(CellPos) -> String,
    ) {
        // Columns that split at the same rows and go on in the same way are one block.
        let mut blocks: Vec<(CellRange, String)> = Vec::new();
        let mut open: Vec<(CellRange, String)> = Vec::new();
        for col in over.start.col..=over.end.col {
            let mut strips: Vec<(CellRange, String)> = Vec::new();
            for row in over.start.row..=over.end.row {
                let pos = CellPos::new(row, col);
                let formula = reads(pos);
                match strips.last_mut() {
                    Some((range, first))
                        if shift(first, i64::from(row - range.start.row), 0) == formula =>
                    {
                        range.end = pos;
                    }
                    _ => strips.push((CellRange::cell(pos), formula)),
                }
            }
            let goes_on = open.len() == strips.len()
                && open.iter().zip(&strips).all(|((block, first), (strip, formula))| {
                    (block.start.row, block.end.row) == (strip.start.row, strip.end.row)
                        && shift(first, 0, i64::from(col - block.start.col)) == *formula
                });
            if goes_on {
                open.iter_mut().for_each(|(block, _)| block.end.col = col);
            } else {
                blocks.append(&mut open);
                open = strips;
            }
        }
        for (block, formula) in blocks.into_iter().chain(open) {
            let line = CellLine { content: Content::Formula(formula), ..line.clone() };
            self.lay(block.start, &line, block);
        }
    }

    /// Puts a line over a range, as a run that starts at `start` reads there. A cell there with a line
    /// of its own keeps it, so a run that would start on one is split around it.
    pub fn lay(&mut self, start: CellPos, line: &CellLine, over: CellRange) {
        let mut waiting = vec![over];
        while let Some(range) = waiting.pop() {
            if self.cells.contains_key(&range.start) {
                waiting.extend(without(range, CellRange::cell(range.start)));
                continue;
            }
            let mut piece = seen_from(start, line, range.start);
            piece.fill = filled(range);
            self.cells.insert(range.start, piece);
        }
    }

    /// For cutting many ranges out: it looks for runs and lines that could not be read once.
    pub fn cutter(&self) -> Cutter<'_> {
        let runs = self.runs().map(|(pos, line)| (*pos, covers(*pos, line))).collect();
        let broken = self.broken().into_iter().map(|(pos, _)| pos).collect();
        Cutter { sheet: self, runs, broken }
    }

    /// The lines that say what a range holds, and nothing outside it: runs that reach over its edge
    /// are cut there. [`paste`](Self::paste) puts them back.
    pub fn cut(&self, range: CellRange) -> Cells {
        self.cutter().cut(range)
    }

    /// Makes each range hold exactly what its lines say, which all lie inside it.
    pub fn paste(&mut self, ranges: &[(CellRange, Cells)]) {
        let holes: Vec<CellRange> = ranges.iter().map(|(range, _)| *range).collect();
        self.carve(&holes);
        for (_, lines) in ranges {
            self.cells.extend(lines.iter().map(|(pos, line)| (*pos, line.clone())));
        }
        self.drop_bare(&holes);
    }

    /// Takes every cell of some ranges out, splitting the runs that reach outside them.
    fn carve(&mut self, ranges: &[CellRange]) {
        let cutter = self.cutter();
        let mut rest = Vec::new();
        for (n, (start, run)) in cutter.runs.iter().enumerate() {
            let holes: Vec<CellRange> =
                ranges.iter().copied().filter(|range| range.overlaps(run)).collect();
            if !holes.is_empty() {
                let parts = cutter.shown(n, *run).into_iter();
                let parts: Vec<_> = parts.flat_map(|part| around(part, &holes)).collect();
                rest.push((*start, self.cells[start].clone(), parts));
            }
        }
        for (start, ..) in &rest {
            self.cells.remove(start);
        }
        for range in ranges {
            let inside = self.cells.range(range.start..=range.end).map(|(pos, _)| *pos);
            for pos in inside.filter(|pos| range.contains(*pos)).collect::<Vec<_>>() {
                self.cells.remove(&pos);
            }
        }
        self.set_aside(|broken| ranges.iter().any(|range| range.contains(broken)));
        for (start, line, parts) in rest {
            for piece in parts {
                self.lay(start, &line, piece);
            }
        }
    }

    /// Gives one cell its content and look, or takes both away. Inside a run, the cell gets a line of
    /// its own that breaks the run's pattern there; one that agrees with the run needs none.
    pub fn put(&mut self, pos: CellPos, cell: Option<CellLine>) {
        let cell = cell.map(|cell| CellLine { fill: None, ..cell }).filter(|cell| !is_empty(cell));
        if self.cells.get(&pos).is_some_and(|line| line.fill.is_some()) {
            self.carve(&[CellRange::cell(pos)]);
        } else {
            self.cells.remove(&pos);
            self.set_aside(|broken| broken == pos);
        }
        let under = self.at(pos);
        if under == cell {
            return;
        }
        // A gap in a run is written down; elsewhere an empty cell is no line at all.
        let gap = under.is_some().then(|| CellLine::new(Content::Blank));
        if let Some(line) = cell.or(gap) {
            self.cells.insert(pos, line);
        }
    }

    /// Takes a range out as the pieces that show there, each a line and the cells it stands for.
    pub fn take_pieces(&mut self, range: CellRange) -> Vec<(CellRange, CellLine)> {
        let pieces = self.pieces(range);
        self.carve(&[range]);
        pieces
    }

    /// The pieces that show in a range, which stay where they are.
    pub fn pieces(&self, range: CellRange) -> Vec<(CellRange, CellLine)> {
        let mut pieces = Vec::new();
        let own = self.cells.range(range.start..=range.end);
        let own = own.filter(|(pos, line)| line.fill.is_none() && range.contains(**pos));
        // Cells of their own come first, since a run keeps out of them.
        pieces.extend(own.map(|(pos, line)| (CellRange::cell(*pos), line.clone())));
        for (start, run) in self.runs_in(range) {
            let line = &self.cells[&start];
            for part in self.shown(start, run).into_iter().filter_map(|part| overlap(part, range)) {
                pieces.push((part, seen_from(start, line, part.start)));
            }
        }
        pieces
    }

    /// Puts pieces that were taken out into place, some rows down and columns to the right. Their formulas
    /// stay as they are. What was there has to be gone.
    pub fn put_down(&mut self, pieces: &[(CellRange, CellLine)], rows: i64, cols: i64) {
        let to = |pos: CellPos| {
            let place = |at: u32, by: i64| u32::try_from(i64::from(at) + by).ok();
            Some(CellPos::new(place(pos.row, rows)?, place(pos.col, cols)?))
        };
        for (range, line) in pieces {
            if let (Some(start), Some(end)) = (to(range.start), to(range.end)) {
                self.lay(start, line, CellRange::new(start, end));
            }
        }
    }

    /// Moves the cells and unreadable lines of a range to other rows and columns, past what is there.
    /// Formulas stay as they are.
    pub fn slide(&mut self, range: CellRange, rows: i64, cols: i64) {
        let to = |at: u32, by: i64| (i64::from(at) + by) as u32;
        let mut broken = Vec::new();
        for (pos, at) in self.broken().into_iter().rev().filter(|(pos, _)| range.contains(*pos)) {
            // The line starts with its address.
            let text = self.notes.remove(at).text;
            let rest = text.trim_start().split_once([' ', '\t']).map_or("", |(_, rest)| rest);
            let pos = CellPos::new(to(pos.row, rows), to(pos.col, cols));
            let text = format!("{pos} {rest}").trim_end().to_string();
            broken.push(Note { before: Some(pos), text });
        }
        let pieces = self.take_pieces(range);
        self.put_down(&pieces, rows, cols);
        self.notes.append(&mut broken);
    }

    /// Empties a range: content, look and all.
    pub fn clear(&mut self, range: CellRange) {
        self.carve(&[range]);
    }

    /// Fills a range from its top left cell, as Excel's fill does. An empty cell there empties the
    /// range.
    pub fn fill(&mut self, range: CellRange) {
        let source = self.at(range.start);
        self.carve(&[range]);
        if let Some(line) = source.filter(|line| !is_empty(line)) {
            self.cells.insert(range.start, CellLine { fill: filled(range), ..line });
        }
    }

    /// Repeats one content over a range, moving a formula's references. `dress` gives the line for a
    /// cell from what is there now, so every cell can keep its own look.
    pub fn repeat(
        &mut self,
        range: CellRange,
        content: &Content,
        dress: impl Fn(Option<&CellLine>) -> CellLine,
    ) {
        // Past the last cell of the sheet, every cell gets the same line.
        let used = self.used().map_or(range.start, |used| used.end);
        let edge = CellPos::new(
            used.row.clamp(range.start.row, range.end.row),
            used.col.clamp(range.start.col, range.end.col),
        );
        let mut old = self.expand();
        old.retain(|pos, _| range.contains(*pos));
        for (broken, _) in self.broken() {
            old.remove(&broken);
        }
        let line = |pos: CellPos| CellLine {
            content: content.clone(),
            fill: None,
            ..dress(old.get(&pos))
        };
        let mut blocks: Vec<(CellRange, CellLine)> = Vec::new();
        let mut open: Vec<(CellRange, CellLine)> = Vec::new();
        for col in range.start.col..=edge.col {
            let end_col = if col == edge.col { range.end.col } else { col };
            // The columns past the edge look like a column with nothing in it.
            let columns =
                if end_col > col { vec![(col, col), (col + 1, end_col)] } else { vec![(col, col)] };
            for (from, to) in columns {
                let mut strips: Vec<(CellRange, CellLine)> = Vec::new();
                let rows = (range.start.row..=edge.row).map(|row| (row, row));
                let rest = (edge.row < range.end.row).then_some((edge.row + 1, range.end.row));
                for (top, bottom) in rows.chain(rest) {
                    let line = line(CellPos::new(top, from));
                    match strips.last_mut() {
                        Some((strip, same)) if *same == line => strip.end.row = bottom,
                        _ => strips.push((
                            CellRange {
                                start: CellPos::new(top, from),
                                end: CellPos::new(bottom, to),
                            },
                            line,
                        )),
                    }
                }
                let goes_on = open.len() == strips.len()
                    && open.iter().zip(&strips).all(|((a, line), (b, other))| {
                        (a.start.row, a.end.row) == (b.start.row, b.end.row) && line == other
                    });
                if goes_on {
                    open.iter_mut().for_each(|(block, _)| block.end.col = to);
                } else {
                    blocks.append(&mut open);
                    open = strips;
                }
            }
        }
        self.carve(&[range]);
        for (block, line) in blocks.into_iter().chain(open).filter(|(_, line)| !is_empty(line)) {
            self.lay(range.start, &line, block);
        }
    }

    /// Writes the formulas again whose own line is in a range. `to` changes a run's formulas in the same
    /// way.
    pub fn rewrite_in(&mut self, range: CellRange, to: impl Fn(&str) -> String) {
        self.cells.update(range.start..=range.end, |pos, line| match &line.content {
            Content::Formula(formula) if range.contains(*pos) => {
                Some(CellLine { content: Content::Formula(to(formula)), ..line.clone() })
            }
            _ => None,
        });
    }

    /// Writes every formula again where it is. `alike` says that `to` changes the formulas of a run in
    /// the same way, as a new sheet name does, so that one stands for them all.
    pub fn rewrite(&mut self, alike: bool, to: impl Fn(&str) -> String) {
        self.rewrite_at(alike, |_, formula| to(formula));
    }

    /// As [`rewrite`](Self::rewrite), for one that also goes by the cell a formula is in.
    pub fn rewrite_at(&mut self, alike: bool, to: impl Fn(CellPos, &str) -> String) {
        let formulas = self.cells.iter().filter_map(|(pos, line)| match &line.content {
            Content::Formula(formula) => Some((*pos, formula.clone(), line.fill)),
            _ => None,
        });
        for (start, formula, fill) in formulas.collect::<Vec<_>>() {
            let first = to(start, &formula);
            let away = |pos: CellPos| {
                (
                    i64::from(pos.row) - i64::from(start.row),
                    i64::from(pos.col) - i64::from(start.col),
                )
            };
            let reads = |pos| {
                let (rows, cols) = away(pos);
                to(pos, &shift(&formula, rows, cols))
            };
            let run = fill.map_or(CellRange::cell(start), |fill| fill.range(start));
            let one = alike
                || run.start == run.end
                || run.cells().all(|pos| {
                    let (rows, cols) = away(pos);
                    reads(pos) == shift(&first, rows, cols)
                });
            if one {
                if first != formula {
                    let line = self.cells.get_mut(&start).expect("the line was just read");
                    line.content = Content::Formula(first);
                }
                continue;
            }
            let line = CellLine { fill: None, ..self.cells[&start].clone() };
            for part in self.lift(start) {
                self.lay_formulas(&line, part, reads);
            }
        }
    }

    /// For putting many cells into one range: it looks for runs and lines that could not be read once,
    /// and not for each cell.
    pub fn writer(&mut self, range: CellRange) -> Writer<'_> {
        let plain = self.runs_in(range).is_empty();
        let broken = self.broken().into_iter().map(|(pos, _)| pos).collect();
        Writer { cells: self, plain, broken }
    }

    /// Makes the runs that reach into a range into single cells there, so that changing many cells in
    /// it does not look for runs again for each.
    pub fn open_up(&mut self, range: CellRange) {
        if self.runs_in(range).is_empty() {
            return;
        }
        // A run past the limit has no cells to show, only its line, so it stays as it is.
        if self.unused_runs().values().any(|run| run.overlaps(&range)) {
            return;
        }
        let mut cells = self.expand();
        cells.retain(|pos, _| range.contains(*pos));
        // The lines that could not be read stay too. Where another line came first, that one counts.
        let notes = self.notes.clone();
        for (broken, _) in self.broken() {
            if !self.cells.contains_key(&broken) {
                cells.remove(&broken);
            }
        }
        self.carve(&[range]);
        self.notes = notes;
        self.cells.extend(cells);
    }

    /// Changes how a range looks and leaves its content alone.
    pub fn restyle(&mut self, range: CellRange, look: &Look) {
        self.dress(range, |line| look.apply(line));
    }

    /// Changes how the cells of a range look, each from how it looks now. `dress` leaves the content
    /// alone, and is given a blank line for the cells that have none.
    pub fn dress(&mut self, range: CellRange, dress: impl Fn(&mut CellLine)) {
        let runs = self.runs_in(range).into_iter();
        let runs: Vec<_> = runs.map(|(start, run)| (start, self.shown(start, run))).collect();
        for (start, parts) in runs {
            let line = self.cells[&start].clone();
            let mut styled = line.clone();
            dress(&mut styled);
            if styled == line {
                continue;
            }
            // Where every cell has a line of its own, the run shows nothing there to change.
            let bare = |part: &CellRange| {
                let own = self.cells.range(part.start..=part.end);
                let own = own.filter(|(pos, _)| part.contains(**pos) && **pos != start).count();
                (own as u64) < u64::from(part.rows()) * u64::from(part.cols())
            };
            let inside: Vec<CellRange> = parts.iter().filter_map(|p| overlap(*p, range)).collect();
            if !inside.iter().any(bare) {
                continue;
            }
            self.cells.remove(&start);
            for piece in parts.into_iter().flat_map(|part| without(part, range)) {
                self.lay(start, &line, piece);
            }
            for part in inside {
                self.lay(start, &styled, part);
            }
        }
        self.cells.update(range.start..=range.end, |pos, line| {
            if line.fill.is_some() || !range.contains(*pos) {
                return None;
            }
            let mut new = line.clone();
            dress(&mut new);
            (new != *line).then_some(new)
        });
        let mut blank = CellLine::new(Content::Blank);
        dress(&mut blank);
        if !is_empty(&blank) {
            for gap in self.gaps(range) {
                self.cells.insert(gap.start, CellLine { fill: filled(gap), ..blank.clone() });
            }
        }
        self.drop_bare(&[range]);
    }

    /// Takes out the lines of a range that say nothing: a bare blank, unless it is a gap in a run.
    fn drop_bare(&mut self, ranges: &[CellRange]) {
        let bare: Vec<CellPos> = self
            .cells
            .iter()
            .filter(|(_, line)| is_empty(line))
            .filter(|(pos, line)| ranges.iter().any(|r| r.overlaps(&covers(**pos, line))))
            .map(|(pos, _)| *pos)
            .collect();
        for pos in bare {
            let line = self.cells.remove(&pos).expect("it was just found");
            if self.at(pos).is_some() {
                self.cells.insert(pos, line);
            }
        }
    }

    /// The parts of a range where there is no cell at all, as rectangles.
    fn gaps(&self, range: CellRange) -> Vec<CellRange> {
        let mut free = vec![range];
        for (pos, _) in self.broken() {
            free = free.into_iter().flat_map(|part| without(part, CellRange::cell(pos))).collect();
        }
        for (pos, line) in self.cells.range(..=range.end) {
            let taken = covers(*pos, line);
            if !taken.overlaps(&range) {
                continue;
            }
            free = free.into_iter().flat_map(|part| without(part, taken)).collect();
        }
        free
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sheet(lines: &str) -> SheetCells {
        let (sheet, problems) = SheetCells::read(&format!("# sheet: Plan\n{lines}"));
        assert_eq!(problems, []);
        sheet
    }

    fn lines(sheet: &SheetCells) -> Vec<String> {
        let text = sheet.write(None);
        let cells = text.lines().filter(|line| !line.starts_with('#'));
        cells.map(|line| line.split_whitespace().collect::<Vec<_>>().join(" ")).collect()
    }

    fn pos(a1: &str) -> CellPos {
        a1.parse().unwrap()
    }

    fn range(a1: &str) -> CellRange {
        a1.parse().unwrap()
    }

    fn number(n: f64) -> Option<CellLine> {
        Some(CellLine::new(Content::Number(n)))
    }

    #[test]
    fn a_cell_reads_through_its_run() {
        let sheet = sheet("C2 =B2+Added  @calc fill:C2:E3\nD3 7");
        assert_eq!(sheet.at(pos("E3")).unwrap().content, Content::Formula("=D3+Added".into()));
        assert_eq!(sheet.at(pos("E3")).unwrap().role, Some(Role::Calc));
        assert_eq!(sheet.at(pos("D3")).unwrap().content, Content::Number(7.0));
        assert_eq!(sheet.at(pos("F2")), None);
        assert_eq!(sheet.used(), Some(range("C2:E3")));
    }

    #[test]
    fn a_cell_that_breaks_a_run_gets_its_own_line_and_one_that_agrees_loses_it() {
        let mut sheet = sheet("C2 =B2*2  fill:C2:F2");
        sheet.put(pos("E2"), number(9.0));
        assert_eq!(lines(&sheet), ["C2 =B2*2 fill:C2:F2", "E2 9"]);
        sheet.put(pos("E2"), None);
        assert_eq!(lines(&sheet), ["C2 =B2*2 fill:C2:F2", "E2 blank"]);
        sheet.put(pos("E2"), Some(CellLine::new(Content::Formula("=D2*2".into()))));
        assert_eq!(lines(&sheet), ["C2 =B2*2 fill:C2:F2"]);
    }

    #[test]
    fn changing_the_first_cell_of_a_run_leaves_the_others_as_they_were() {
        let mut row = sheet("C2 =B2*2  @calc fill:C2:F2");
        row.put(pos("C2"), number(1.0));
        assert_eq!(lines(&row), ["C2 1", "D2 =C2*2 @calc fill:D2:F2"]);

        let mut block = sheet("C2 =B2*2  fill:C2:D4\nC3 5");
        let before = block.expand();
        block.put(pos("C2"), None);
        let mut after = before;
        after.remove(&pos("C2"));
        assert_eq!(block.expand(), after);
    }

    #[test]
    fn clearing_and_filling_split_runs_and_never_overlap_them() {
        let mut sheet = sheet("B2 =A2  @calc fill:B2:F6\nC3 1\nH1 2");
        let before = sheet.expand();
        sheet.clear(range("C3:D4"));
        let mut after = before.clone();
        after.retain(|p, _| !range("C3:D4").contains(*p));
        assert_eq!(sheet.expand(), after);

        sheet.put(pos("C2"), number(3.0));
        sheet.fill(range("C2:C6"));
        for (p, cell) in sheet.expand() {
            match range("C2:C6").contains(p) {
                true => assert_eq!(cell.content, Content::Number(3.0)),
                false => assert_eq!(cell, before[&p]),
            }
        }
        let (read, problems) = SheetCells::read(&sheet.write(None));
        assert_eq!(problems, []);
        assert_eq!(read.expand(), sheet.expand());
    }

    #[test]
    fn a_line_that_could_not_be_read_is_set_aside_when_its_cell_changes() {
        let text = "# sheet: Plan\nB2 =A2  fill:B2:D2\nC2 oops\n";
        let (mut sheet, problems) = SheetCells::read(text);
        assert_eq!(problems.len(), 1);
        assert_eq!(sheet.at(pos("C2")).unwrap().content, Content::Error(ErrorCode::Unreadable));
        sheet.put(pos("C2"), number(4.0));
        assert_eq!(sheet.at(pos("C2")).unwrap().content, Content::Number(4.0));
        assert_eq!(sheet.notes[0].text, "# duplicate: C2 oops");
    }

    #[test]
    fn a_look_reaches_part_of_a_run_and_empty_cells() {
        let mut sheet = sheet("A1 \"Year\"\nB1 =A1  @calc fill:B1:E1");
        let look = Look { role: Some(Some(Role::Header)), ..Look::default() };
        sheet.restyle(range("A1:C2"), &look);
        assert_eq!(
            lines(&sheet),
            [
                "A1 \"Year\" @header",
                "B1 =A1 @header fill:B1:C1",
                "D1 =C1 @calc fill:D1:E1",
                "A2 blank @header fill:A2:C2"
            ]
        );
        let none = Look { role: Some(None), ..Look::default() };
        sheet.restyle(range("A2:C2"), &none);
        assert_eq!(lines(&sheet).len(), 3);
        // A gap in a run stays a gap when its look goes.
        sheet.put(pos("C1"), None);
        sheet.restyle(range("C1"), &look);
        sheet.restyle(range("C1"), &none);
        assert_eq!(sheet.at(pos("C1")).unwrap().content, Content::Blank);
    }

    #[test]
    fn random_edits_never_touch_other_cells() {
        // A small generator, so a failure repeats.
        let mut seed = 7u32;
        let mut next = |most: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) % most + 1
        };
        // It starts with runs that overlap and a line that does not read.
        let text =
            "B2 =J1 fill:B2:F6\nC3 2 fill:C3:H8\nD2 #? 1\nE4 =K9 fill:E4:F5\nG7 1 fill:G7:H8\n";
        let mut sheet =
            SheetCells::read(&format!("# sheet: Plan\n{}", text.replace(" fill", "  fill"))).0;
        assert_eq!(sheet.broken().len(), 1);
        for step in 0..2000 {
            let a = CellPos::new(next(8), next(8));
            let b = CellPos::new((a.row + next(4) - 1).min(8), (a.col + next(4) - 1).min(8));
            let area = CellRange::new(a, b);
            let before = sheet.expand();
            let touched = match next(5) {
                1 => {
                    let formula = format!("={}+{step}", CellPos::new(next(8) + 8, next(8) + 8));
                    sheet.put(a, Some(CellLine::new(Content::Formula(formula))));
                    CellRange::cell(a)
                }
                2 => {
                    sheet.put(a, None);
                    CellRange::cell(a)
                }
                3 => {
                    sheet.clear(area);
                    area
                }
                4 => {
                    let role = [None, Some(Role::Input), Some(Role::Total)][next(3) as usize - 1];
                    sheet.restyle(area, &Look { role: Some(role), ..Look::default() });
                    for (pos, cell) in sheet.expand() {
                        if area.contains(pos) && cell.content != Content::Blank {
                            assert_eq!(cell.role, role);
                            assert_eq!(cell.content, before[&pos].content);
                        }
                    }
                    area
                }
                _ => {
                    sheet.fill(area);
                    area
                }
            };
            let outside = |cells: Cells| {
                let real = |c: &CellLine| !is_empty(c);
                cells
                    .into_iter()
                    .filter(|(p, c)| !touched.contains(*p) && real(c))
                    .collect::<Vec<_>>()
            };
            assert_eq!(outside(sheet.expand()), outside(before), "step {step}");
            let (read, problems) = SheetCells::read(&sheet.write(None));
            // Only what it started with is reported: the runs that overlap, and the line that did not
            // read, which is set aside once its cell was edited.
            let known = |text: &str| {
                ["overlaps the one at", "`1` is not an attribute", "set aside"]
                    .iter()
                    .any(|k| text.contains(k))
            };
            assert!(problems.iter().all(|p| known(&p.message)), "step {step}: {problems:?}");
            assert_eq!(read.cells, sheet.cells);
        }
    }

    #[test]
    fn cells_outside_an_edit_keep_what_they_show() {
        // A line that does not read is never replaced by the run around it.
        let mut broken = SheetCells::read("# sheet: Plan\nB2 =A2  fill:B2:D2\nC2 #oops 1\n").0;
        broken.put(pos("B2"), number(5.0));
        let error = Content::Error(ErrorCode::Unreadable);
        assert_eq!(broken.at(pos("C2")).unwrap().content, error);
        assert_eq!(broken.at(pos("D2")).unwrap().content, Content::Formula("=C2".into()));
        // Of two runs that overlap, the one that won keeps winning.
        let mut runs = SheetCells::read("# sheet: Plan\nB2 1  fill:B2:D4\nC3 9  fill:C3:E5\n").0;
        runs.put(pos("C3"), number(5.0));
        assert_eq!(runs.at(pos("D3")).unwrap().content, Content::Number(9.0));
        let mut runs = SheetCells::read("# sheet: Plan\nB2 1  fill:B2:F10\nC3 9  fill:C3:D10\n").0;
        runs.clear(range("B2:B5"));
        assert_eq!(runs.at(pos("C8")).unwrap().content, Content::Number(9.0));
    }

    #[test]
    fn a_second_line_that_does_not_read_takes_nothing_from_a_run() {
        let mut sheet = SheetCells::read("# sheet: Plan\nB2 =A2  fill:B2:D2\nB2 #oops 1\n").0;
        sheet.put(pos("D2"), number(5.0));
        assert_eq!(sheet.at(pos("B2")).unwrap().content, Content::Formula("=A2".into()));
        assert_eq!(sheet.at(pos("C2")).unwrap().content, Content::Formula("=B2".into()));
    }

    fn range_of(a1: &str, sheet: &SheetCells) -> (CellRange, Cells) {
        (range(a1), sheet.cut(range(a1)))
    }

    #[test]
    fn a_range_cut_out_goes_back_as_it_was() {
        let all = "A1 1\nB1 =A1*2  @calc fill:B1:E3\nC2 7  @input\nD2 blank\nG1 blank  @input\n";
        let whole = sheet(all);
        let range: CellRange = "C1:D3".parse().unwrap();
        let lines = whole.cut(range);
        assert!(lines.iter().all(|(pos, line)| {
            let end = covers(*pos, line).end;
            range.contains(*pos) && range.contains(end)
        }));
        let mut other = whole.clone();
        other.clear("A1:G3".parse().unwrap());
        other.paste(&[(range, lines.clone())]);
        let inside = |s: &SheetCells| -> Vec<_> {
            s.expand().into_iter().filter(|(pos, _)| range.contains(*pos)).collect()
        };
        assert_eq!(inside(&other), inside(&whole));
        assert_eq!(other.expand().len(), inside(&whole).len());

        let mut changed = whole.clone();
        changed.put(CellPos::new(1, 3), Some(CellLine::new(Content::Number(9.0))));
        changed.clear("D1:D3".parse().unwrap());
        changed.paste(&[(range, lines.clone())]);
        assert_eq!(changed.expand(), whole.expand());

        // Several ranges at once are the same as one after the other.
        let parts = ["C1:C2", "D2:D3", "G1:G1"].map(|a1| range_of(a1, &whole));
        let mut blank = whole.clone();
        blank.clear("B1:G3".parse().unwrap());
        let (mut at_once, mut in_turn) = (blank.clone(), blank);
        at_once.paste(&parts);
        parts.iter().for_each(|part| in_turn.paste(std::slice::from_ref(part)));
        assert_eq!(at_once.expand(), in_turn.expand());
        assert_eq!(at_once.expand().len(), 5);
    }

    #[test]
    fn a_repeated_value_keeps_each_cell_s_look() {
        let text =
            "# sheet: Plan\nB2 1  @input\nC2 2  fmt:percent1 fill:C2:C4\nD3 3  fmt:currency0\n";
        let keep = |old: Option<&CellLine>| old.cloned().unwrap_or(CellLine::new(Content::Blank));
        let mut sheet = SheetCells::read(text).0;
        sheet.repeat(range("B2:E6"), &Content::Formula("=A1".into()), keep);
        assert_eq!(
            lines(&sheet),
            [
                "B2 =A1 @input",
                "C2 =B1 fmt:percent1 fill:C2:C4",
                "D2 =C1",
                "E2 =D1 fill:E2:E6",
                "B3 =A2 fill:B3:B6",
                "D3 =C2 fmt:currency0",
                "D4 =C3 fill:D4:D6",
                "C5 =B4 fill:C5:C6"
            ]
        );
        let mut sheet = SheetCells::read(text).0;
        sheet.repeat(range("B2:E6"), &Content::Blank, keep);
        let left =
            ["B2 blank @input", "C2 blank fmt:percent1 fill:C2:C4", "D3 blank fmt:currency0"];
        assert_eq!(lines(&sheet), left);
    }

    #[test]
    fn runs_open_up_only_where_asked() {
        let text = "# sheet: Plan\nB2 =A2  fill:B2:C5\nC3 #oops 1\n";
        let mut sheet = SheetCells::read(text).0;
        let before = sheet.expand();
        sheet.open_up(range("B3:C4"));
        assert_eq!(sheet.expand(), before);
        assert_eq!(sheet.at(pos("C3")).unwrap().content, Content::Error(ErrorCode::Unreadable));
        assert!(sheet.cells[&pos("B3")].fill.is_none() && sheet.cells[&pos("B5")].fill.is_some());
    }

    #[test]
    fn opening_up_loses_nothing() {
        // A second line that does not read, and a run past the limit.
        let text = "# sheet: Plan\nB2 =A2  fill:B2:D2\nB2 #oops 1\n";
        let mut sheet = SheetCells::read(text).0;
        sheet.open_up(range("A1:D9"));
        assert_eq!(sheet.at(pos("B2")).unwrap().content, Content::Formula("=A2".into()));
        assert_eq!(sheet.broken().len(), 1);
        let text =
            "# sheet: Plan\nA1 1  fill:A1:B1048576\nC1 =A1  fill:C1:C9\nD1 =A1  fill:D1:D9\n";
        let mut sheet = SheetCells::read(text).0;
        let before = sheet.clone();
        assert!(!sheet.unused_runs().is_empty());
        sheet.open_up(range("C1:C5"));
        for start in ["A1", "D1"] {
            assert_eq!(sheet.cells.get(&pos(start)), before.cells.get(&pos(start)));
        }
        sheet.open_up(range("A1:B5"));
        assert_eq!(sheet.cells.get(&pos("A1")), before.cells.get(&pos("A1")));
    }

    #[test]
    fn a_run_splits_only_where_its_formulas_part() {
        let mut sheet = sheet("B2 =A2*2  @calc fill:B2:B6\nC2 =A9  fill:C2:C3");
        // A4 went to Z1.
        sheet.rewrite(
            false,
            |formula| {
                if formula == "=A4*2" { "=Z1*2".into() } else { formula.to_string() }
            },
        );
        assert_eq!(
            lines(&sheet),
            [
                "B2 =A2*2 @calc fill:B2:B3",
                "C2 =A9 fill:C2:C3",
                "B4 =Z1*2 @calc",
                "B5 =A5*2 @calc fill:B5:B6"
            ]
        );
        sheet.rewrite(true, |formula| formula.replace("*2", "*3"));
        assert!(lines(&sheet).contains(&"B5 =A5*3 @calc fill:B5:B6".to_string()));
    }
}
