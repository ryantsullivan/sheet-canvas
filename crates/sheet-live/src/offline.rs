//! A dashboard with only what it needs to work on its own, for a file that nobody runs the engine
//! for. Its filters and controls calculate there, so what follows them keeps its formulas. Everything else is the
//! value it had, and what the dashboard does not read is not in the file at all.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use serde_json::{Map as Json, Value, json};
use sheet_kit::SheetKit;
use sheet_model::calc::{CellRef, RangeRef};
use sheet_model::cells::{CellLine, Content, SheetCells};
use sheet_model::files::{Control, Item, Options, Pivot, TileKind, Words};
use sheet_model::formula::{Mention, mentions};
use sheet_model::{CellPos, CellRange, CellValue, ErrorCode, MAX_COLS, MAX_ROWS};
use sheet_trace::Model;
use yrs::{Doc, ReadTxn, StateVector, Transact};

use crate::blocks;
use crate::board::{self, Asked, Board, Shows, TileView};
use crate::chart;
use crate::controls;
use crate::export;
use crate::session::{Draft, Refused, Session, Table};
use crate::target::{self, Target};
use crate::wire::{self, Files, Wire};

/// How many filters, and how many controls, are tried before the file is trusted.
const TRIED: usize = 12;

/// A dashboard that needs nothing else.
pub struct Offline {
    /// What the workbook's document holds there.
    pub files: Files,
    /// The document, as a page takes it from the server.
    pub document: Vec<u8>,
    /// The texts that its formulas come to, by their cells. They are not in the files.
    pub texts: Vec<(String, String)>,
    pub kit: SheetKit,
    /// For `TODAY` and `NOW`.
    pub timezone: Option<String>,
    /// The names of the sheets that have cells in the file.
    pub sheets: Vec<String>,
    /// Why all cells of the workbook are in the file, when they are.
    pub whole: Option<String>,
    /// What a person should know about it, as sentences.
    pub notes: Vec<String>,
}

/// The dashboard of a sheet for a file of its own. Refused when it would show something else there.
pub fn offline(session: &Session, id: &str) -> Result<Offline, Refused> {
    if let Some(problem) = session.calc_problem() {
        return Err(Refused(format!("The workbook cannot be calculated: {problem}")));
    }
    let now = session.at_this_moment();
    let session = now.as_ref().unwrap_or(session);
    let shown = board::board(session, id, &every_row(session, id)?)?;
    if let Some(tile) = shown.tiles.iter().find(|tile| tile.waiting) {
        return Err(Refused(format!(
            "The tile `{}` still waits for its values. Try again in a moment.",
            tile.title.as_ref().map_or(&tile.id, |title| &title.text)
        )));
    }

    let mut needs = Needs::new(session, id)?;
    needs.follow();
    let mut whole = needs.picks.clone().map(|cell| {
        format!("{cell} picks the cells it reads as it runs, as INDIRECT and OFFSET do")
    });
    if whole.is_none() {
        let files = needs.files();
        let found = Trial::of(session, id, &files)?.compare(&shown, &needs)?;
        match found.wrong {
            None => return needs.answered(finish(session, &shown, &needs, files, None, found)),
            // Such as a formula that asks which cells hold formulas.
            Some(what) => whole = Some(format!("{what} would show something else without them")),
        }
    }
    needs.take_all();
    let files = needs.files();
    let found = Trial::of(session, id, &files)?.compare(&shown, &needs)?;
    if let Some(what) = &found.wrong {
        needs.answered(())?;
        let why = shown.tiles.iter().find_map(|tile| tile.problem.as_ref());
        let why = why.map(|why| format!(" A tile has a problem: {why}")).unwrap_or_default();
        return Err(Refused(format!(
            "{what} would show something else in a file of its own, so nothing was saved.{why}"
        )));
    }
    needs.answered(finish(session, &shown, &needs, files, whole, found))
}

/// Every table with all its rows, so that all of them are compared.
fn every_row(session: &Session, id: &str) -> Result<Asked, Refused> {
    let file = board::file(session, id)?;
    let all = file.tiles.iter().filter_map(Item::known).map(|tile| tile.id.clone());
    Ok(Asked { all: all.collect(), ..Asked::default() })
}

fn finish(
    session: &Session,
    shown: &Board,
    needs: &Needs,
    files: Files,
    whole: Option<String>,
    found: Found,
) -> Offline {
    let mut notes = Vec::new();
    notes.extend(found.moving.iter().map(|what| {
        format!(
            "{what} has numbers that change each time they are calculated, so it was not compared."
        )
    }));
    notes.extend(shown.problems.iter().cloned());
    for filter in &shown.filters {
        if let Some(problem) = &filter.problem {
            notes.push(format!("The filter `{}`: {problem}", filter.label));
        }
    }
    for control in &shown.controls {
        if let Some(problem) = &control.problem {
            notes.push(format!("The control `{}`: {problem}", control.label));
        }
    }
    for tile in &shown.tiles {
        if let Some(problem) = &tile.problem {
            let name = tile.title.as_ref().map_or(&tile.id, |title| &title.text);
            notes.push(format!("The tile `{name}`: {problem}"));
        }
    }
    for block in session.blocks().iter().filter(|block| block.id.starts_with("data/")) {
        let at = &block.at;
        let sheet = session.index(&at.sheet).unwrap_or(u32::MAX);
        let is_in = |cell: &CellRef| cell.sheet == sheet && at.range.contains(cell.cell);
        if needs.cells.iter().any(is_in) {
            notes.push(format!(
                "The rows of {} are as they were when the file was made. They do not follow the data file.",
                block.name
            ));
        }
    }
    let mut kit = session.kit().clone();
    // They are for whoever works on the kit, and can name folders of this computer.
    kit.notes.clear();
    kit.reviewer = None;
    let has_cells = |id: &&String| {
        let mut lines = files.sheets.get(*id).into_iter().flat_map(|sheet| sheet.cells.values());
        **id == needs.dashboard || lines.any(|line| line.content != Content::Blank)
    };
    let sheets = session.order().iter().filter(has_cells);
    let texts = needs
        .cells
        .iter()
        .filter(|at| needs.is_live(**at) && needs.model.graph.formula(**at).is_some());
    // An array has more texts than the one in the cell of its formula.
    let texts = texts.flat_map(|at| {
        let range = needs.model.array(*at).unwrap_or(CellRange::cell(at.cell));
        range.cells().map(|cell| CellRef { sheet: at.sheet, cell })
    });
    let texts = texts.filter_map(|at| match session.value_at(at) {
        CellValue::Text(text) => Some((needs.address(at), text)),
        _ => None,
    });
    Offline {
        texts: texts.collect(),
        sheets: sheets.map(|id| session.sheet_name(id).to_string()).collect(),
        document: document(&files),
        files,
        kit,
        timezone: session.timezone.clone(),
        whole,
        notes,
    }
}

fn document(files: &Files) -> Vec<u8> {
    let doc = Doc::new();
    wire::write(&mut doc.transact_mut(), &Wire::changes(&Wire::default(), &files.wire()));
    doc.transact().encode_state_as_update_v1(&StateVector::default())
}

// ---- what the file needs

struct Needs<'a> {
    session: &'a Session,
    model: Model<'a>,
    /// The cells that can show something else once a filter is set, and those that are read as formulas.
    live: BTreeSet<CellRef>,
    /// Live formulas that can fill the cells below and beside them, more or fewer each time.
    fillers: Vec<CellRef>,
    cells: BTreeSet<CellRef>,
    /// The sheets that something reads, also where that part of them is blank.
    on: BTreeSet<u32>,
    /// The pivots that follow a filter. The page works them out itself.
    pivots: BTreeSet<String>,
    seen: HashSet<RangeRef>,
    next: Vec<RangeRef>,
    /// A needed formula that picks its cells as it runs.
    picks: Option<String>,
    /// Everything there is goes along.
    all: bool,
    dashboard: String,
    charts: BTreeSet<String>,
    /// The tables that a tile shows, by their place.
    shown: Vec<Target>,
    /// What the files name: `Trips[Region]`, `Plan!B4` or `Margin`.
    named: Vec<String>,
    /// What each part of the dashboard reads itself: its words, then each filter, each control and each tile.
    parts: Vec<Vec<RangeRef>>,
    /// A pivot that follows a filter and is made from a data file, which the file cannot read.
    from_data: Option<String>,
}

impl<'a> Needs<'a> {
    fn new(session: &'a Session, id: &str) -> Result<Self, Refused> {
        let model = Model::with_results(session.book(), session.kit(), session.results(), |at| {
            session.value_at(at)
        });
        let mut needs = Self {
            session,
            model,
            live: BTreeSet::new(),
            fillers: Vec::new(),
            cells: BTreeSet::new(),
            on: BTreeSet::new(),
            pivots: BTreeSet::new(),
            seen: HashSet::new(),
            next: Vec::new(),
            picks: None,
            all: false,
            dashboard: id.to_string(),
            charts: BTreeSet::new(),
            shown: Vec::new(),
            named: Vec::new(),
            parts: vec![Vec::new()],
            from_data: None,
        };
        needs.start(id)?;
        Ok(needs)
    }

    /// What the dashboard itself reads, by the same rules as [`board::board`]. What is not there is
    /// its problem in the file as well.
    fn start(&mut self, id: &str) -> Result<(), Refused> {
        let session = self.session;
        let file = board::file(session, id)?;
        let mut set = Vec::new();
        let mut by = Vec::new();
        self.words(&file.title);
        self.words(&file.subtitle);
        self.words(&file.takeaway);
        for filter in file.filters.iter().filter_map(Item::known) {
            self.parts.push(Vec::new());
            for cell in std::iter::once(&filter.cell).chain(&filter.to) {
                self.named.push(cell.clone());
                if let Ok(at) = target::resolve(session, cell) {
                    set.extend(
                        self.place(&at).map(|at| CellRef { sheet: at.sheet, cell: at.range.start }),
                    );
                    self.need(&at);
                }
            }
            self.words(&filter.label);
            for text in filter.columns.iter().chain(&filter.options) {
                self.range(text);
            }
            let columns = filter.columns.iter().filter_map(|text| chart::cells(session, text).ok());
            by.extend(columns.filter_map(|at| self.place(&at)));
        }
        for knob in file.controls.iter().filter_map(Item::known) {
            self.parts.push(Vec::new());
            self.named.push(knob.cell.clone());
            if let Ok(at) = target::resolve(session, &knob.cell) {
                set.extend(
                    self.place(&at).map(|at| CellRef { sheet: at.sheet, cell: at.range.start }),
                );
                self.need(&at);
            }
            self.words(&knob.label);
            if let Some(Options::Cells(cells)) = &knob.options {
                self.range(cells);
            }
        }
        let mut firsts = Vec::new();
        for tile in &file.tiles {
            self.parts.push(Vec::new());
            let Item::Known(tile) = tile else { continue };
            self.words(&tile.title);
            match &tile.kind {
                TileKind::Kpi { value, compare, trend, .. } => {
                    self.first(value);
                    if let Some(compare) = compare {
                        self.first(&compare.to);
                        self.words(&compare.label);
                    }
                    trend.iter().for_each(|trend| self.range(trend));
                }
                TileKind::Chart { chart } => {
                    self.charts.insert(chart.clone());
                    let Ok(spec) = chart::spec(session, chart) else { continue };
                    for series in &spec.series {
                        self.words(&series.name);
                        self.range(&series.values);
                        series.x.iter().for_each(|x| self.range(x));
                        // The formula says which filter a click on the chart sets.
                        if let Ok(at) = chart::cells(session, &series.values) {
                            firsts.extend(self.place(&at));
                        }
                    }
                    spec.categories.iter().for_each(|text| self.range(text));
                }
                TileKind::Table { source, columns, sort, .. } => {
                    self.named.push(source.clone());
                    let Ok(at) = target::resolve(session, source) else { continue };
                    let table = session.named_tables().into_iter().find(|table| table.at == at);
                    self.shown.push(at.clone());
                    // Which of its rows show depends on the columns that filters pick from.
                    let Some(place) = self.place(&at) else { continue };
                    let own = by.iter().filter(|range| {
                        range.sheet == place.sheet && range.range.overlaps(&place.range)
                    });
                    self.parts.last_mut().expect("it starts with one").extend(own);
                    match table.filter(|_| !columns.is_empty()) {
                        None => self.need(&at),
                        // Its other columns are nobody's business.
                        Some(table) => {
                            let sorted = sort.iter().map(|sort| &sort.column);
                            columns.iter().chain(sorted).for_each(|name| self.column(&table, name));
                        }
                    }
                }
                TileKind::Note { text } => self.words(&Some(text.clone())),
            }
        }
        self.find_live(set, firsts);
        Ok(())
    }

    fn place(&self, at: &Target) -> Option<RangeRef> {
        Some(RangeRef { sheet: self.session.index(&at.sheet)?, range: at.range })
    }

    fn need(&mut self, at: &Target) {
        let Some(range) = self.place(at) else { return };
        // A cell without content can still say how its values look.
        let lines = self.session.cells(&at.sheet).range(at.range.start..=at.range.end);
        let blank = lines.filter(|(pos, line)| {
            at.range.contains(**pos) && line.content == Content::Blank && line.format.is_some()
        });
        self.cells.extend(blank.map(|(pos, _)| CellRef { sheet: range.sheet, cell: *pos }));
        self.next.push(range);
        self.parts.last_mut().expect("it starts with one").push(range);
    }

    fn range(&mut self, text: &str) {
        self.named.push(text.to_string());
        if let Ok(at) = chart::cells(self.session, text) {
            self.need(&at);
        }
    }

    fn first(&mut self, text: &str) {
        self.named.push(text.to_string());
        if let Ok(at) = target::resolve(self.session, text) {
            self.need(&Target { range: CellRange::cell(at.range.start), sheet: at.sheet });
        }
    }

    fn words(&mut self, words: &Option<Words>) {
        if let Some(cell) = words.as_ref().and_then(Words::cell) {
            self.first(cell);
        }
    }

    fn column(&mut self, table: &Table, name: &str) {
        let lower = name.trim().to_lowercase();
        let Some(at) = table.columns.iter().position(|own| own.trim().to_lowercase() == lower)
        else {
            return;
        };
        let (range, col) = (table.at.range, table.at.range.start.col + at as u32);
        let start = CellPos::new(range.start.row, col);
        let range = CellRange::new(start, CellPos::new(range.end.row, col));
        self.need(&Target { sheet: table.at.sheet.clone(), range });
    }

    /// Finds what follows the cells that the filters set.
    fn find_live(&mut self, set: Vec<CellRef>, firsts: Vec<RangeRef>) {
        let mut next = set;
        // Nobody knows before it runs whether a formula that picks its cells picks one of these.
        let picks = self.model.graph.formulas().filter(|(_, formula)| formula.dynamic);
        next.extend(picks.map(|(at, _)| at));
        while let Some(at) = next.pop() {
            if !self.live.insert(at) {
                continue;
            }
            next.extend(self.model.used_by(at));
            if self.model.can_fill(at) {
                self.fillers.push(at);
                next.extend(self.model.graph.readers(room(at)));
            }
        }
        let firsts = firsts.into_iter().map(|at| CellRef { sheet: at.sheet, cell: at.range.start });
        self.live.extend(firsts);
    }

    /// Collects the cells, and those that their formulas read.
    fn follow(&mut self) {
        while let Some(range) = self.next.pop() {
            if !self.seen.insert(range) {
                continue;
            }
            self.on.insert(range.sheet);
            let mut found: Vec<CellRef> = self.model.graph.filled(range).collect();
            for (at, from) in self.model.spilled(range) {
                found.push(if self.live.contains(&from) { from } else { at });
            }
            let fillers = self
                .fillers
                .iter()
                .filter(|at| at.sheet == range.sheet && room(**at).range.overlaps(&range.range));
            found.extend(fillers);
            for at in found {
                if self.cells.insert(at) && self.live.contains(&at) {
                    self.follow_cell(at);
                }
            }
        }
    }

    fn follow_cell(&mut self, at: CellRef) {
        let session = self.session;
        let sheet = &session.order()[at.sheet as usize];
        let pivot = session.blocks().iter().find(|block| {
            block.at.sheet == *sheet
                && block.at.range.contains(at.cell)
                && session.typed_in(sheet, CellRange::cell(at.cell)).is_none()
        });
        if let Some(pivot) = pivot {
            if pivot.made_from.is_some() {
                self.from_data = Some(pivot.name.clone());
            }
            if self.pivots.insert(pivot.id.clone()) {
                self.next.extend(blocks::reads(session, pivot));
            }
        } else if let Some(formula) = self.model.graph.formula(at) {
            if formula.dynamic {
                self.picks.get_or_insert_with(|| session.address(sheet, CellRange::cell(at.cell)));
            }
            self.on.extend(formula.reads.iter().map(|read| read.range.sheet));
            let reads = formula.reads.iter().filter(|read| !read.place_only);
            self.next.extend(reads.map(|read| read.range));
        }
    }

    /// Takes every cell with its formula, where a part of the workbook is not enough.
    fn take_all(&mut self) {
        self.all = true;
        for (sheet, id) in (0..).zip(self.session.order()) {
            self.on.insert(sheet);
            let cells = self.session.cells(id).keys();
            self.cells.extend(cells.map(|cell| CellRef { sheet, cell: *cell }));
        }
        self.pivots.clear();
        for block in self.session.blocks().iter().filter(|block| block.id.starts_with("pivots/")) {
            let sheet = self.session.index(&block.at.sheet);
            let is_in = |at: &CellRef| Some(at.sheet) == sheet && block.at.range.contains(at.cell);
            match block.made_from {
                None => _ = self.pivots.insert(block.id.clone()),
                // Whatever picks its cells could pick these.
                Some(_) if self.live.iter().any(is_in) => self.from_data = Some(block.name.clone()),
                // Its numbers stay as they are.
                Some(_) => {}
            }
        }
    }

    fn is_live(&self, at: CellRef) -> bool {
        self.all || self.live.contains(&at)
    }

    /// The answer, unless a filter would leave a pivot without its numbers.
    fn answered<T>(&self, answer: T) -> Result<T, Refused> {
        match &self.from_data {
            None => Ok(answer),
            Some(name) => Err(Refused(format!(
                "The pivot {name} reads its data file again for each filter, and a file of its own cannot \
                 do that. Show the linked rows on a sheet and make the numbers with formulas over them, \
                 such as SUMIFS."
            ))),
        }
    }

    fn address(&self, at: CellRef) -> String {
        self.session.address(&self.session.order()[at.sheet as usize], CellRange::cell(at.cell))
    }

    /// The parts of the dashboard with a number that is another one each time it is calculated.
    fn moving(&self) -> Vec<bool> {
        let mut next = self.session.restless_formulas();
        let mut found = BTreeSet::new();
        if !next.is_empty() {
            let picks = self.model.graph.formulas().filter(|(_, formula)| formula.dynamic);
            next.extend(picks.map(|(at, _)| at));
        }
        while let Some(at) = next.pop() {
            if found.insert(at) {
                next.extend(self.model.used_by(at));
                next.extend(self.model.array(at).into_iter().flat_map(|range| {
                    range.cells().map(move |cell| CellRef { sheet: at.sheet, cell })
                }));
            }
        }
        let is_in = |range: &RangeRef| {
            found.iter().any(|at| at.sheet == range.sheet && range.range.contains(at.cell))
        };
        self.parts.iter().map(|part| part.iter().any(is_in)).collect()
    }

    // ---- the files

    fn files(&self) -> Files {
        let session = self.session;
        let mut parts: BTreeMap<String, Value> = BTreeMap::new();
        let mut copy = |path: String| {
            if let Some(part) = session.files().parts.get(&path) {
                parts.insert(path, part.clone());
            }
        };
        copy("styles.json".into());
        copy(format!("dashboards/{}.json", self.dashboard));
        self.charts.iter().for_each(|id| copy(format!("charts/{id}.json")));
        self.pivots.iter().for_each(|id| copy(format!("{id}.json")));
        parts.extend(controls::preset_files(session, &self.dashboard));

        // Every word that can be a name or a table, to tell which of those are used.
        let mut said = Said::default();
        self.named.iter().for_each(|text| said.add(text));
        for id in &self.pivots {
            let part = parts.get(&format!("{id}.json"));
            let pivot = part.and_then(|part| serde_json::from_value::<Pivot>(part.clone()).ok());
            let Some(pivot) = pivot else { continue };
            said.add(&pivot.source);
            pivot.reads().for_each(|text| said.add(text));
        }
        for (at, formula) in self.model.graph.formulas() {
            if self.is_live(at) && self.cells.contains(&at) {
                said.add(&formula.text);
            }
        }
        let names = self.names(&mut said);

        let mut cells = self.cells.clone();
        for (path, table, part) in self.tables(&parts) {
            let Some(sheet) = session.index(&table.at.sheet) else { continue };
            let is_live = |at: &CellRef| {
                at.sheet == sheet
                    && table.at.range.contains(at.cell)
                    && self.is_live(*at)
                    && self.model.graph.formula(*at).is_some()
            };
            let is_used = self.all
                || self.shown.contains(&table.at)
                || said.has(&table.name)
                || self.cells.iter().any(is_live);
            if !is_used {
                continue;
            }
            parts.insert(path, part);
            let CellRange { start, end } = table.at.range;
            let header = (start.col..=end.col).map(|col| CellPos::new(start.row, col));
            let header = header.filter(|pos| session.cells(&table.at.sheet).contains_key(pos));
            cells.extend(header.map(|cell| CellRef { sheet, cell }));
        }

        let mut sheets = BTreeMap::new();
        // The dashboard is there also while nothing on it is read.
        let read = cells.iter().map(|at| at.sheet).chain(self.on.iter().copied());
        for at in read.chain(session.index(&self.dashboard)).collect::<BTreeSet<_>>() {
            let id = &session.order()[at as usize];
            let own = &session.files().sheets[id];
            let mut sheet = SheetCells::new(own.name.clone());
            // The rows and columns stay where they are, so every address is right.
            (sheet.rows, sheet.cols) = (own.rows.clone(), own.cols.clone());
            if let Some(corner) = self.corner(at) {
                sheet.cells.insert(corner, CellLine::new(Content::Blank));
            }
            sheets.insert(id.clone(), sheet);
        }
        for at in cells {
            let id = &session.order()[at.sheet as usize];
            let sheet = sheets.get_mut(id).expect("every sheet with a cell is there");
            if let Some(line) = self.line(id, at) {
                sheet.cells.insert(at.cell, line);
            }
        }
        for id in sheets.keys() {
            let path = format!("sheets/{id}.json");
            // `SUBTOTAL` leaves out the rows that are hidden.
            let rows = session.files().parts.get(&path).and_then(|part| part.get("rows"));
            if let Some(rows) = rows {
                parts.insert(path, json!({ "version": 1, "rows": rows }));
            }
        }

        let mut book = Json::new();
        for key in ["version", "name"] {
            if let Some(value) = session.files().book.get(key) {
                book.insert(key.into(), value.clone());
            }
        }
        let order = session.order().iter().filter(|id| sheets.contains_key(*id));
        book.insert("sheets".into(), order.map(|id| json!({ "id": id })).collect());
        book.insert("names".into(), names.into());
        Files { book, sheets, parts }
    }

    /// The last row and column that are in use on a sheet whatever the filters are. Lists of values end
    /// there, so they have to end there in the file as well.
    fn corner(&self, sheet: u32) -> Option<CellPos> {
        let id = &self.session.order()[sheet as usize];
        let own = self.session.files().sheets.get(id)?.used().map(|used| used.end);
        let blocks = self.session.blocks().iter();
        let blocks =
            blocks.filter(|block| block.at.sheet == *id && !self.pivots.contains(&block.id));
        let all = room(CellRef { sheet, cell: CellPos::new(1, 1) });
        let spilled = self.model.spilled(all).filter(|(_, from)| !self.is_live(*from));
        let ends = own.into_iter().chain(blocks.map(|block| block.at.range.end));
        let ends = ends.chain(spilled.map(|(at, _)| at.cell));
        ends.reduce(|a, b| CellPos::new(a.row.max(b.row), a.col.max(b.col)))
    }

    /// The defined names that what is `said` uses, and those that these use.
    fn names(&self, said: &mut Said) -> Vec<Value> {
        let all = self.session.files().book.get("names").and_then(Value::as_array);
        let mut left: Vec<&Value> = all.into_iter().flatten().collect();
        let mut used = Vec::new();
        loop {
            let before = used.len();
            left.retain(|name| {
                let text = |key: &str| name.get(key).and_then(Value::as_str).unwrap_or_default();
                let is_used = self.all || said.has(text("name"));
                if is_used {
                    said.add(text("ref"));
                    used.push((*name).clone());
                }
                !is_used
            });
            if used.len() == before {
                return used;
            }
        }
    }

    /// The tables of the workbook, and those that linked rows and pivots are there: the file's path,
    /// the table and the file.
    fn tables(&self, parts: &BTreeMap<String, Value>) -> Vec<(String, Table, Value)> {
        let session = self.session;
        let own = session.tables().into_iter().filter_map(|(id, table)| {
            let path = format!("tables/{id}.json");
            let part = session.files().parts.get(&path)?.clone();
            Some((path, table, part))
        });
        let mut out: Vec<_> = own.collect();
        for block in session.blocks() {
            let Some(table) = block.table() else { continue };
            if parts.contains_key(&format!("{}.json", block.id)) {
                continue;
            }
            let id = block.id.replace('/', "-");
            let is_free =
                |id: &String| !session.files().parts.contains_key(&format!("tables/{id}.json"));
            let mut ids = std::iter::once(id.clone()).chain((2..).map(|n| format!("{id}-{n}")));
            let id = ids.find(is_free).expect("numbers never run out");
            let part = serde_json::to_value(export::file_table(session, &table));
            let part = part.expect("a table is JSON");
            out.push((format!("tables/{id}.json"), table, part));
        }
        out
    }

    /// What a cell of the file holds.
    fn line(&self, sheet: &str, at: CellRef) -> Option<CellLine> {
        let session = self.session;
        let line = session.cells(sheet).get(&at.cell);
        let mut blocks = session.blocks().iter().filter(|block| self.pivots.contains(&block.id));
        if blocks.any(|block| block.at.sheet == sheet && block.at.range.contains(at.cell)) {
            // The page fills it, and what is written under it only says how it looks.
            let own = session.files().sheets.get(sheet)?.cells.get(&at.cell);
            return own.map(|line| alone(line, line.content.clone()));
        }
        let is_live = self.is_live(at);
        let value = || blocks::content(&session.value(sheet, at.cell));
        let Some(line) = line else {
            // An array fills it, and that one is live or its value stands here.
            return (!is_live).then(|| CellLine::new(value()));
        };
        let content = match &line.content {
            Content::Formula(_) if !is_live => value(),
            Content::Blank => match self.model.filled_by(at) {
                Some(from) if !self.is_live(from) => value(),
                _ => Content::Blank,
            },
            content => content.clone(),
        };
        Some(alone(line, content))
    }
}

/// A cell with this content that looks as its line says. What this version does not know of it stays
/// behind.
fn alone(line: &CellLine, content: Content) -> CellLine {
    CellLine { content, fill: None, other: Vec::new(), ..line.clone() }
}

/// The words that formulas and references use, in lowercase.
#[derive(Default)]
struct Said(HashSet<String>);

impl Said {
    fn add(&mut self, text: &str) {
        self.0.extend(mentions(text).into_iter().filter_map(|mention| match mention {
            Mention::Word(word) | Mention::Call(word) => Some(word.to_lowercase()),
            Mention::Sheet(_) => None,
        }));
    }

    fn has(&self, name: &str) -> bool {
        self.0.contains(&name.to_lowercase())
    }
}

/// Where the formula of a cell can put its results.
fn room(at: CellRef) -> RangeRef {
    let range = CellRange::new(at.cell, CellPos::new(MAX_ROWS, MAX_COLS));
    RangeRef { sheet: at.sheet, range }
}

// ---- whether it is right

/// The workbook and what the file makes of it, side by side.
struct Trial<'a> {
    session: &'a Session,
    alone: Session,
    id: &'a str,
    asked: Asked,
}

impl<'a> Trial<'a> {
    fn of(session: &'a Session, id: &'a str, files: &Files) -> Result<Self, Refused> {
        let doc = Doc::new();
        wire::write(&mut doc.transact_mut(), &Wire::changes(&Wire::default(), &files.wire()));
        let mut alone = Session::new("page", session.kit().clone(), session.new_calc());
        alone.set_timezone(session.timezone.clone());
        alone.sync(&doc);
        Ok(Self { session, alone, id, asked: every_row(session, id)? })
    }

    /// Compares them as the dashboard is now, and with each of its filters set to something else.
    fn compare(&self, shown: &Board, needs: &Needs) -> Result<Found, Refused> {
        let moving = needs.moving();
        let mut found = Found::default();
        let board = |session: &Session| board::board(session, self.id, &self.asked);
        found.compare(shown, &board(&self.alone)?, &moving);
        for filter in shown.filters.iter().filter(|f| f.problem.is_none()).take(TRIED) {
            let other = match filter.control {
                Control::Choice => {
                    let other = filter.options.iter().find(|option| **option != filter.value);
                    other.map(|option| json!(option))
                }
                Control::Toggle => Some(json!(filter.value != "TRUE")),
                Control::Dates => filter.span.as_ref().map(|(_, last)| match &filter.value {
                    day if day == last => json!(board::ALL),
                    _ => json!({ "from": last, "to": last }),
                }),
            };
            let Some(other) = other.filter(|_| found.wrong.is_none()) else { continue };
            // It cannot be set in the workbook either.
            if board::choose(self.session, self.id, &filter.cell, &other).is_err() {
                continue;
            }
            let there = with(self.session, self.id, &filter.cell, &other)?;
            let Ok(here) = with(&self.alone, self.id, &filter.cell, &other) else {
                found.wrong = Some(format!("The filter `{}`", filter.label));
                continue;
            };
            found.compare(&board(&there)?, &board(&here)?, &moving);
        }
        for control in shown.controls.iter().filter(|c| c.at_work()).take(TRIED) {
            let Some(other) = control.another().filter(|_| found.wrong.is_none()) else { continue };
            if board::choose(self.session, self.id, &control.cell, &other).is_err() {
                continue;
            }
            let there = with(self.session, self.id, &control.cell, &other)?;
            let Ok(here) = with(&self.alone, self.id, &control.cell, &other) else {
                found.wrong = Some(format!("The control `{}`", control.label));
                continue;
            };
            found.compare(&board(&there)?, &board(&here)?, &moving);
        }
        Ok(found)
    }
}

/// What came of comparing them. Each is the start of a sentence.
#[derive(Default)]
struct Found {
    /// The first part that is not the same and should be.
    wrong: Option<String>,
    /// Those that are never the same twice.
    moving: BTreeSet<String>,
}

impl Found {
    /// `moving` says so of the words, then of each filter, each control and each tile. Those still have to work.
    fn compare(&mut self, a: &Board, b: &Board, moving: &[bool]) {
        let mut part =
            |at: usize, is_same: bool, works: bool, what: &dyn Fn() -> String| match moving.get(at)
            {
                _ if is_same => {}
                Some(true) if works => _ = self.moving.insert(what()),
                _ => _ = self.wrong.get_or_insert_with(what),
            };
        let words = |board: &Board| {
            (
                board.title.clone(),
                board.title_problem.clone(),
                board.subtitle.clone(),
                board.takeaway.clone(),
                board.problems.clone(),
            )
        };
        let read = |board: &Board| {
            let said = [&board.subtitle, &board.takeaway]
                .map(|said| said.as_ref().map(|s| s.problem.is_some()));
            (board.title_problem.is_some(), said)
        };
        part(0, words(a) == words(b), read(a) == read(b), &|| "The text at the top".into());
        let is_whole = a.filters.len() == b.filters.len()
            && a.controls.len() == b.controls.len()
            && a.presets == b.presets
            && a.tiles.len() == b.tiles.len();
        part(usize::MAX, is_whole, is_whole, &|| "The dashboard".into());
        for (at, (a, b)) in (1..).zip(a.filters.iter().zip(&b.filters)) {
            let works = a.problem.is_some() == b.problem.is_some();
            part(at, a == b, works, &|| format!("The filter `{}`", a.label));
        }
        let before = 1 + a.filters.len();
        for (at, (a, b)) in (before..).zip(a.controls.iter().zip(&b.controls)) {
            let works = a.problem.is_some() == b.problem.is_some();
            part(at, a == b, works, &|| format!("The control `{}`", a.label));
        }
        for (at, (a, b)) in (before + a.controls.len()..).zip(a.tiles.iter().zip(&b.tiles)) {
            let name = || a.title.as_ref().map_or(&a.id, |title| &title.text);
            part(at, a == b, gist(a) == gist(b), &|| format!("The tile `{}`", name()));
        }
    }
}

/// What stays the same of a tile when only its numbers change: whether it has a problem, an error or
/// nothing to show, and how many columns or series it has.
fn gist(tile: &TileView) -> (bool, bool, bool, usize) {
    let is_error = |value: &CellValue| matches!(value, CellValue::Error { .. });
    let (error, empty, size) = match &tile.shows {
        Shows::Kpi { value, trend, .. } => (trend.iter().any(is_error), value.is_none(), 1),
        Shows::Chart { data, .. } => {
            let mut values = data.series.iter().flat_map(|series| &series.values);
            let error = values.any(is_error);
            (error, data.categories.is_empty(), data.series.len())
        }
        Shows::Table(table) => {
            let mut cells = table.rows.iter().flatten();
            let error = cells.any(|text| ErrorCode::parse(text).is_some());
            (error, table.rows.is_empty(), table.columns.len())
        }
        Shows::Note { text } => (text.problem.is_some(), false, 1),
        Shows::Unknown => (false, true, 0),
    };
    (tile.problem.is_some(), error, empty, size)
}

/// A copy of the workbook with one of its filters set.
fn with(session: &Session, id: &str, filter: &str, value: &Value) -> Result<Session, Refused> {
    let mut draft = Draft::new(session);
    board::write(&mut draft, board::choose(session, id, filter, value)?);
    let mut copy = session.shadow()?;
    copy.try_out(&draft.changes());
    Ok(copy)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sheet_model::CellValue;

    /// A workbook that is calculated, from its cells and its other files.
    fn open(sheets: &[(&str, &str)], names: Value, parts: &[(&str, Value)]) -> Session {
        let listed: Vec<Value> = sheets.iter().map(|(id, _)| json!({ "id": id })).collect();
        let Value::Object(book) =
            json!({ "version": 1, "name": "Trips", "sheets": listed, "names": names })
        else {
            unreachable!()
        };
        let sheets = sheets.iter().map(|(id, text)| (id.to_string(), SheetCells::read(text).0));
        let parts = parts.iter().map(|(path, part)| (path.to_string(), part.clone()));
        let files = Files { book, sheets: sheets.collect(), parts: parts.collect() };
        let doc = Doc::new();
        wire::write(&mut doc.transact_mut(), &Wire::changes(&Wire::default(), &files.wire()));
        let mut session =
            Session::new("t", SheetKit::neutral(), Box::new(sheet_calc::Engine::new()));
        session.sync(&doc);
        session
    }

    const TRIPS: &str = "# sheet: Trips
A1 \"Region\"  role:header
B1 \"Fare\"  role:header
C1 \"Guide\"  role:header
D1 \"Net\"  role:header
A2 \"North\"
B2 10
C2 \"Ada\"
D2 =B2*Rates!A1
A3 \"South\"
B3 20
C3 \"Ben\"
D3 =B3*Rates!A1
A4 \"North\"
B4 30
C4 \"Cy\"
D4 =B4*Rates!A1
";
    const RATES: &str = "# sheet: Rates\nA1 0.5\nA2 \"secret plans\"\n";

    fn trips() -> (&'static str, Value) {
        let columns = ["Region", "Fare", "Guide", "Net"];
        (
            "tables/trips.json",
            json!({"version": 1, "name": "Trips", "ref": "Trips!A1:D4", "columns": columns}),
        )
    }

    fn board_with(tiles: Value) -> (&'static str, Value) {
        let filter = json!({"cell": "Board!B1", "control": "choice", "columns": ["Trips[Region]"]});
        ("dashboards/board.json", json!({"version": 1, "filters": [filter], "tiles": tiles}))
    }

    fn kpi(cell: &str) -> Value {
        json!({ "id": "one", "type": "kpi", "value": cell })
    }

    const WANTED: &str = "B1 \"All\"\nB2 =IF(B1=\"All\",\"<>All\",B1)\n";

    fn text(offline: &Offline) -> String {
        format!("{:?}", offline.files)
    }

    /// What the first tile shows in the file with a choice made.
    fn chosen(session: &Session, offline: &Offline, choice: &str) -> board::Shows {
        let trial = Trial::of(session, "board", &offline.files).unwrap();
        let set = with(&trial.alone, "board", "Region", &json!(choice)).unwrap();
        board::board(&set, "board", &Asked::default()).unwrap().tiles.remove(0).shows
    }

    #[test]
    fn the_file_has_what_follows_the_filters_and_values_for_the_rest() {
        let cells = format!(
            "# sheet: Board\n{WANTED}B3 =SUMIFS(Trips[Net],Trips[Region],B2)\nB9 =Rates!A2\n"
        );
        let session = open(
            &[("board", &cells), ("trips", TRIPS), ("rates", RATES)],
            json!([{"name": "Hush", "ref": "Rates!A2"}]),
            &[
                trips(),
                board_with(json!([kpi("Board!B3")])),
                ("comments/a.json", json!({"x": "psst"})),
            ],
        );
        let offline = offline(&session, "board").unwrap();
        assert_eq!((&offline.whole, &offline.notes), (&None, &vec![]));
        assert_eq!(offline.sheets, ["Board", "Trips"]);
        let trips = &offline.files.sheets["trips"].cells;
        // Net does not follow the filter, so the rate behind it is not needed.
        assert_eq!(trips[&CellPos::new(2, 4)].content, Content::Number(5.0));
        assert!(!trips.contains_key(&CellPos::new(2, 2)), "nothing shows the fares");
        let text = text(&offline);
        for gone in ["Ada", "secret", "psst", "Hush", "Rates"] {
            assert!(!text.contains(gone), "{gone}: {text}");
        }
        let board::Shows::Kpi { value, .. } = chosen(&session, &offline, "South") else { panic!() };
        assert_eq!(value.as_deref(), Some("10"));
    }

    #[test]
    fn a_table_takes_only_the_columns_it_shows_and_is_filtered_by() {
        let tile = json!({"id": "one", "type": "table", "source": "Trips", "columns": ["Fare"],
            "sort": {"column": "Net"}});
        let cells = format!("# sheet: Board\n{WANTED}");
        let session = open(
            &[("board", &cells), ("trips", TRIPS), ("rates", RATES)],
            json!([]),
            &[trips(), board_with(json!([tile]))],
        );
        let offline = offline(&session, "board").unwrap();
        assert_eq!(offline.whole, None);
        assert!(!text(&offline).contains("Ada"));
        let board::Shows::Table(table) = chosen(&session, &offline, "North") else { panic!() };
        assert_eq!(table.rows, [["10"], ["30"]]);
    }

    #[test]
    fn a_chart_keeps_the_formula_that_ties_it_to_a_filter() {
        let cells = format!(
            "# sheet: Board\n{WANTED}A5 \"North\"\nA6 \"South\"\n\
             B5 =SUMIFS(Trips[Fare],Trips[Region],A5)\nB6 =SUMIFS(Trips[Fare],Trips[Region],A6)\n"
        );
        let chart = json!({"version": 1, "type": "bar", "categories": "Board!A5:A6",
            "series": [{"values": "Board!B5:B6"}]});
        let tile = json!({"id": "one", "type": "chart", "chart": "by-region"});
        let session = open(
            &[("board", &cells), ("trips", TRIPS), ("rates", RATES)],
            json!([]),
            &[trips(), board_with(json!([tile])), ("charts/by-region.json", chart)],
        );
        let offline = offline(&session, "board").unwrap();
        assert_eq!(offline.whole, None);
        let board::Shows::Chart { filter, .. } = chosen(&session, &offline, "All") else {
            panic!()
        };
        assert_eq!(filter.as_deref(), Some("Board!B1"));
        let board = &offline.files.sheets["board"].cells;
        assert_eq!(board[&CellPos::new(6, 2)].content, Content::Number(20.0));
    }

    #[test]
    fn a_result_of_many_cells_grows_and_shrinks_with_the_filter() {
        let cells = format!(
            "# sheet: Board\n{WANTED}D1 =FILTER(Trips[Fare],IF(B1=\"All\",TRUE,Trips[Region]=B1),0)\n\
             F1 =SUM(D2:D9)\n"
        );
        let session = open(
            &[("board", &cells), ("trips", TRIPS), ("rates", RATES)],
            json!([]),
            &[trips(), board_with(json!([kpi("Board!F1")]))],
        );
        let offline = offline(&session, "board").unwrap();
        assert_eq!(offline.whole, None);
        let board::Shows::Kpi { value, .. } = chosen(&session, &offline, "North") else { panic!() };
        assert_eq!(value.as_deref(), Some("30"));
    }

    #[test]
    fn a_formula_that_picks_its_cells_takes_the_whole_workbook_and_says_so() {
        let cells = format!(
            "# sheet: Board\n{WANTED}B3 =SUMIFS(Trips[Fare],Trips[Region],B2)*INDIRECT(\"Rates!A1\")\n"
        );
        let session = open(
            &[("board", &cells), ("trips", TRIPS), ("rates", RATES)],
            json!([]),
            &[
                trips(),
                board_with(json!([kpi("Board!B3")])),
                ("comments/a.json", json!({"x": "psst"})),
            ],
        );
        let offline = offline(&session, "board").unwrap();
        assert!(
            offline.whole.as_ref().unwrap().starts_with("Board!B3 picks"),
            "{:?}",
            offline.whole
        );
        assert_eq!(offline.sheets, ["Board", "Trips", "Rates"]);
        assert!(!text(&offline).contains("psst"));
        let board::Shows::Kpi { value, .. } = chosen(&session, &offline, "South") else { panic!() };
        assert_eq!(value.as_deref(), Some("10"));
    }

    #[test]
    fn a_pivot_that_follows_a_filter_is_worked_out_in_the_file() {
        // The table's own column follows the filter, and the pivot adds that up.
        let trips_text =
            TRIPS.replace("*Rates!A1", "*IF(OR(Board!$B$1=\"All\",Board!$B$1=A2),1,0)");
        let cells = format!("# sheet: Board\n{WANTED}");
        let pivot = json!({"version": 1, "name": "ByRegion", "source": "Trips", "at": "Board!E1",
            "rows": [{"column": "Region"}], "values": [{"column": "Net", "as": "sum"}]});
        let session = open(
            &[("board", &cells), ("trips", &trips_text), ("rates", RATES)],
            json!([]),
            &[trips(), board_with(json!([kpi("Board!F2")])), ("pivots/by-region.json", pivot)],
        );
        assert!(session.blocks()[0].problem.is_none(), "{:?}", session.blocks());
        let offline = offline(&session, "board").unwrap();
        assert!(offline.files.parts.contains_key("pivots/by-region.json"));
        let trial = Trial::of(&session, "board", &offline.files).unwrap();
        assert_ne!(trial.alone.value("board", CellPos::new(2, 6)), CellValue::Blank);
    }

    #[test]
    fn a_dashboard_that_cannot_be_right_is_refused() {
        let session = open(&[("board", "# sheet: Board\nA1 1\n")], json!([]), &[]);
        assert!(offline(&session, "board").err().unwrap().0.contains("no dashboard"));
    }

    #[test]
    fn the_file_says_what_is_wrong_with_a_tile() {
        let cells = format!("# sheet: Board\n{WANTED}B3 =1/0\n");
        let session = open(
            &[("board", &cells), ("trips", TRIPS), ("rates", RATES)],
            json!([]),
            &[trips(), board_with(json!([kpi("Board!B3")]))],
        );
        let offline = offline(&session, "board").unwrap();
        assert_eq!(offline.notes, ["The tile `one`: Its cell shows #DIV/0!."]);
    }

    #[test]
    fn numbers_that_change_each_time_do_not_bring_the_workbook_along() {
        let cells =
            format!("# sheet: Board\n{WANTED}B3 =SUMIFS(Trips[Fare],Trips[Region],B2)+RAND()\n");
        let session = open(
            &[("board", &cells), ("trips", TRIPS), ("rates", RATES)],
            json!([]),
            &[trips(), board_with(json!([kpi("Board!B3")]))],
        );
        let offline = offline(&session, "board").unwrap();
        assert_eq!(offline.whole, None);
        assert!(!text(&offline).contains("secret"));
        assert!(offline.notes[0].starts_with("The tile `one` has numbers that change"));
    }

    #[test]
    fn a_name_inside_another_word_is_not_used() {
        let mut tile = kpi("Fares");
        tile["title"] = json!("Separate fares");
        let session = open(
            &[
                ("board", &format!("# sheet: Board\n{WANTED}B3 =SUM(Trips[Fare])\n")),
                ("trips", TRIPS),
                ("rates", RATES),
            ],
            json!([{"name": "Rate", "ref": "=0.35"}, {"name": "Fares", "ref": "Board!B3"}]),
            &[trips(), board_with(json!([tile]))],
        );
        let offline = offline(&session, "board").unwrap();
        assert_eq!(offline.whole, None);
        assert_eq!(offline.files.book["names"], json!([{"name": "Fares", "ref": "Board!B3"}]));
    }

    #[test]
    fn what_formulas_come_to_is_there_to_be_looked_through() {
        let cells = format!("# sheet: Board\n{WANTED}B3 =\"to \"&B2\n");
        let session = open(
            &[("board", &cells), ("trips", TRIPS), ("rates", RATES)],
            json!([]),
            &[trips(), board_with(json!([kpi("Board!B3")]))],
        );
        let texts = offline(&session, "board").unwrap().texts;
        assert!(texts.contains(&("Board!B3".into(), "to <>All".into())), "{texts:?}");
    }

    #[test]
    fn a_blank_cell_on_another_sheet_brings_only_that_sheet_along() {
        let sum = "SUMIFS(Trips[Fare],Trips[Region],B2)-Rates!B9+ROWS(Hidden!A:A)*0+SUM(Empty!A1)";
        let cells = format!("# sheet: Board\n{WANTED}B3 ={sum}\n");
        let session = open(
            &[
                ("board", &cells),
                ("trips", TRIPS),
                ("rates", RATES),
                ("hidden", "# sheet: Hidden\nA1 \"psst\"\n"),
                ("empty", "# sheet: Empty\n"),
            ],
            json!([]),
            &[trips(), board_with(json!([kpi("Board!B3")]))],
        );
        let offline = offline(&session, "board").unwrap();
        assert_eq!(offline.whole, None);
        assert_eq!(offline.sheets, ["Board", "Trips"]);
        assert!(!text(&offline).contains("secret") && !text(&offline).contains("psst"));
        let board::Shows::Kpi { value, .. } = chosen(&session, &offline, "South") else { panic!() };
        assert_eq!(value.as_deref(), Some("20"));
    }

    #[test]
    fn spare_cells_of_a_chart_do_not_bring_the_workbook_along() {
        let notes = format!("{RATES}B1 1\nB2 2\nC40 \"private\"\n");
        let chart = json!({"version": 1, "type": "bar", "categories": "Rates!A50:A60",
            "series": [{"values": "Rates!B1:B100"}]});
        let tile = json!({"id": "one", "type": "chart", "chart": "spare"});
        let cells = format!("# sheet: Board\n{WANTED}");
        let session = open(
            &[("board", &cells), ("trips", TRIPS), ("rates", &notes)],
            json!([]),
            &[trips(), board_with(json!([tile])), ("charts/spare.json", chart)],
        );
        let offline = offline(&session, "board").unwrap();
        assert_eq!(offline.whole, None);
        assert!(!text(&offline).contains("private"));
    }

    #[test]
    fn a_filter_that_cannot_be_set_does_not_stop_the_rest() {
        let filter = json!({"cell": "Board!B1", "control": "dates", "columns": ["Trips[Fare]"]});
        let board = json!({"version": 1, "filters": [filter], "tiles": [kpi("Board!B3")]});
        let cells = "# sheet: Board\nB3 =SUM(Trips[Fare])\n";
        let session = open(
            &[("board", cells), ("trips", TRIPS), ("rates", RATES)],
            json!([]),
            &[trips(), ("dashboards/board.json", board)],
        );
        assert_eq!(offline(&session, "board").unwrap().whole, None);
    }

    #[test]
    fn rows_that_a_random_column_picks_are_not_compared() {
        let sample = TRIPS.replace("=B", "=IF(RAND()<2,\"A\",\"B\")&B");
        let filter = json!({"cell": "Board!B1", "control": "choice", "columns": ["Trips[Net]"]});
        let tile = json!({"id": "one", "type": "table", "source": "Trips", "columns": ["Fare"]});
        let board = json!({"version": 1, "filters": [filter], "tiles": [tile]});
        let session = open(
            &[("board", "# sheet: Board\nB1 \"All\"\n"), ("trips", &sample), ("rates", RATES)],
            json!([]),
            &[trips(), ("dashboards/board.json", board)],
        );
        let mut needs = Needs::new(&session, "board").unwrap();
        needs.follow();
        assert_eq!(needs.moving(), [false, true, true]);
    }

    #[test]
    fn a_tile_that_moves_still_has_to_work() {
        let one = |formula: &str| {
            let cells = format!("# sheet: Board\n{WANTED}B3 {formula}\n");
            let parts = [trips(), board_with(json!([kpi("Board!B3")]))];
            let session = open(&[("board", &cells), ("trips", TRIPS)], json!([]), &parts);
            board::board(&session, "board", &Asked::default()).unwrap()
        };
        let compare = |a: &str, b: &str| {
            let mut found = Found::default();
            found.compare(&one(a), &one(b), &[false, false, true]);
            found
        };
        let moved = compare("1", "2");
        assert_eq!((moved.wrong, moved.moving.len()), (None, 1));
        assert_eq!(compare("1", "=1/0").wrong.as_deref(), Some("The tile `one`"));
    }

    #[test]
    fn every_text_of_an_array_is_there_to_be_looked_through() {
        let cells = format!(
            "# sheet: Board\n{WANTED}D1 =FILTER(Trips[Guide]&\"!\",IF(B1=\"All\",TRUE,Trips[Region]=B1))\n"
        );
        let tile = json!({"id": "one", "type": "table", "source": "Board!D1:D9"});
        let session = open(
            &[("board", &cells), ("trips", TRIPS), ("rates", RATES)],
            json!([]),
            &[trips(), board_with(json!([tile]))],
        );
        let texts = offline(&session, "board").unwrap().texts;
        assert!(texts.contains(&("Board!D2".into(), "Ben!".into())), "{texts:?}");
    }
}
