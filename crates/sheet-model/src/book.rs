//! A whole workbook: every file of its folder, read into types and written back. There is no I/O
//! here; the caller reads the files and applies the [`Changes`].

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::calc::{
    CalcBook, CalcName, CalcSheet, CalcTable, RangeRef, filtered_lines, fold, has_data_row,
    hidden_lines,
};
use crate::cells::{SheetCells, is_sheet_name};
use crate::files::{
    Band, Chart, Dashboard, DataSource, Pivot, PublishedRange, Scenario, SheetEntry, SheetSettings,
    Styles, Suggestion, Table, Thread, TileKind, Walkthrough, WorkbookFile,
};
use crate::json::{file_text, read_json};
use crate::reference::{SheetRange, is_name, name_formula};

/// The files of a workbook folder by their path inside it, such as `sheets/plan.cells`.
pub type Files = BTreeMap<String, String>;

#[derive(Clone, Debug, PartialEq)]
pub struct Sheet {
    pub cells: SheetCells,
    pub settings: SheetSettings,
}

impl Sheet {
    pub fn new(name: impl Into<String>) -> Self {
        Self { cells: SheetCells::new(name), settings: SheetSettings::default() }
    }
}

/// A workbook. Everything but the workbook file itself is kept by id.
#[derive(Clone, Debug, PartialEq)]
pub struct Book {
    pub workbook: WorkbookFile,
    pub styles: Styles,
    pub sheets: BTreeMap<String, Sheet>,
    /// Settings whose sheet has no cells file, kept in case the sheet comes back.
    pub loose_settings: BTreeMap<String, SheetSettings>,
    pub tables: BTreeMap<String, Table>,
    pub charts: BTreeMap<String, Chart>,
    /// Each by the id of the sheet it shows.
    pub dashboards: BTreeMap<String, Dashboard>,
    /// Linked data files.
    pub data: BTreeMap<String, DataSource>,
    pub pivots: BTreeMap<String, Pivot>,
    pub scenarios: BTreeMap<String, Scenario>,
    pub walkthroughs: BTreeMap<String, Walkthrough>,
    pub comments: BTreeMap<String, Thread>,
    pub suggestions: BTreeMap<String, Suggestion>,
    pub published: BTreeMap<String, PublishedRange>,
}

/// Something in a workbook's files that a person should look at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileProblem {
    pub file: String,
    /// The line, counted from 1, when it is known.
    pub line: Option<usize>,
    pub message: String,
}

impl fmt::Display for FileProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.line {
            Some(line) => write!(f, "{}, line {line}: {}", self.file, self.message),
            None => write!(f, "{}: {}", self.file, self.message),
        }
    }
}

/// What saving a workbook does to its folder.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Changes {
    /// Files to write, with their new text.
    pub write: Files,
    /// Files whose sheet, chart or other content is gone.
    pub remove: BTreeSet<String>,
    /// Files that should change but hold something that cannot be read, or would after the change.
    /// They are left alone, so nothing in them is lost, and the change is not saved.
    pub blocked: BTreeSet<String>,
}

const WORKBOOK: &str = "workbook.json";
const STYLES: &str = "styles.json";

impl Book {
    /// A workbook with no sheets.
    pub fn new(name: impl Into<String>) -> Self {
        Self::empty(WorkbookFile {
            version: crate::files::V1,
            name: name.into(),
            sheets: Vec::new(),
            names: Vec::new(),
            watched: Vec::new(),
            moves: 0,
            kit: None,
            mode: None,
            state: None,
            other: Default::default(),
        })
    }

    fn empty(workbook: WorkbookFile) -> Self {
        Self {
            workbook,
            styles: Styles::default(),
            sheets: BTreeMap::new(),
            loose_settings: BTreeMap::new(),
            tables: BTreeMap::new(),
            charts: BTreeMap::new(),
            dashboards: BTreeMap::new(),
            data: BTreeMap::new(),
            pivots: BTreeMap::new(),
            scenarios: BTreeMap::new(),
            walkthroughs: BTreeMap::new(),
            comments: BTreeMap::new(),
            suggestions: BTreeMap::new(),
            published: BTreeMap::new(),
        }
    }

    /// Reads a folder's files. Only a `workbook.json` that cannot be read keeps a workbook from
    /// opening; a problem in any other file leaves out as little as it can.
    pub fn read(files: &Files) -> Result<(Self, Vec<FileProblem>), FileProblem> {
        let text = files.get(WORKBOOK).ok_or_else(|| problem(WORKBOOK, "the file is missing"))?;
        let mut book = Self::empty(parse(WORKBOOK, text)?);
        let mut problems = Vec::new();
        for (file, text) in files {
            if let Err(found) = book.take(file, text, &mut problems) {
                problems.push(found);
            }
        }
        problems.extend(book.inconsistencies(files));
        Ok((book, problems))
    }

    fn take(
        &mut self,
        file: &str,
        text: &str,
        problems: &mut Vec<FileProblem>,
    ) -> Result<(), FileProblem> {
        match place(file) {
            Some(Place::Workbook) => {}
            Some(Place::Styles) => self.styles = parse(file, text)?,
            Some(Place::Cells(id)) => {
                let (cells, found) = SheetCells::read(text);
                problems.extend(found.into_iter().map(|p| FileProblem {
                    file: file.to_string(),
                    line: Some(p.line),
                    message: p.message,
                }));
                let settings = SheetSettings::default();
                self.sheets.insert(id.to_string(), Sheet { cells, settings });
            }
            // `<id>.cells` sorts before `<id>.json`, so the sheet is there by now.
            Some(Place::Settings(id)) => {
                let settings = parse(file, text)?;
                match self.sheets.get_mut(id) {
                    Some(sheet) => sheet.settings = settings,
                    None => {
                        insert(&mut self.loose_settings, id, settings);
                        return Err(problem(file, format!("there is no sheets/{id}.cells")));
                    }
                }
            }
            Some(Place::Table(id)) => insert(&mut self.tables, id, parse(file, text)?),
            Some(Place::Chart(id)) => insert(&mut self.charts, id, parse(file, text)?),
            Some(Place::Dashboard(id)) => insert(&mut self.dashboards, id, parse(file, text)?),
            Some(Place::Data(id)) => insert(&mut self.data, id, parse(file, text)?),
            Some(Place::Pivot(id)) => insert(&mut self.pivots, id, parse(file, text)?),
            Some(Place::Scenario(id)) => insert(&mut self.scenarios, id, parse(file, text)?),
            Some(Place::Walkthrough(id)) => {
                insert(&mut self.walkthroughs, id, parse(file, text)?);
            }
            Some(Place::Thread(id)) => insert(&mut self.comments, id, parse(file, text)?),
            Some(Place::Suggestion(id)) => insert(&mut self.suggestions, id, parse(file, text)?),
            Some(Place::Published(id)) => insert(&mut self.published, id, parse(file, text)?),
            // The same as the published range beside it, for whoever reads no JSON.
            None if is_copy(file) => {}
            None => return Err(problem(file, "this version does not know this file; it is kept")),
        }
        Ok(())
    }

    /// Adds an empty sheet at the end, or in place of the one with this id. It takes up settings
    /// that were left without their sheet. None when the id cannot be one, by [`is_id`].
    pub fn add_sheet(&mut self, id: &str, name: impl Into<String>) -> Option<&mut Sheet> {
        if !is_id(id) {
            return None;
        }
        if !self.workbook.sheets.iter().any(|entry| entry.id == id) {
            let other = Default::default();
            self.workbook.sheets.push(SheetEntry { id: id.to_string(), hidden: false, other });
        }
        let mut sheet = Sheet::new(name);
        if let Some(settings) = self.loose_settings.remove(id) {
            sheet.settings = settings;
        }
        self.sheets.insert(id.to_string(), sheet);
        self.sheets.get_mut(id)
    }

    /// Things that each file is fine with but the workbook is not.
    fn inconsistencies(&self, files: &Files) -> Vec<FileProblem> {
        let mut found = Vec::new();
        let mut listed = BTreeSet::new();
        for entry in &self.workbook.sheets {
            if !listed.insert(&entry.id) {
                found.push(problem(WORKBOOK, format!("the sheet `{}` is listed twice", entry.id)));
            } else if !files.contains_key(&format!("sheets/{}.cells", entry.id)) {
                found.push(problem(WORKBOOK, format!("there is no sheets/{}.cells", entry.id)));
            }
        }
        let mut titles: HashMap<String, &str> = HashMap::new();
        for id in self.sheets.keys() {
            let file = format!("sheets/{id}.cells");
            if !listed.contains(id) {
                found.push(problem(&file, "the sheet is not listed in workbook.json"));
            }
            if let Some(first) = titles.insert(fold(self.sheet_name(id)), id) {
                let message = format!("the sheet `{first}` has the same name");
                found.push(problem(&file, message));
            }
        }
        let sheets = self.sheets.iter().map(|(id, sheet)| (id, &sheet.settings));
        for (id, settings) in sheets.chain(&self.loose_settings) {
            let file = format!("sheets/{id}.json");
            let validation = settings.validation.iter().map(|item| item.known().is_some());
            let conditional = settings.conditional.iter().map(|item| item.known().is_some());
            for (list, items) in [
                ("validation", validation.collect::<Vec<_>>()),
                ("conditional", conditional.collect()),
            ] {
                for (i, _) in items.iter().enumerate().filter(|(_, known)| !**known) {
                    let message = format!("rule {} of `{list}` cannot be read; it is kept", i + 1);
                    found.push(problem(&file, message));
                }
            }
        }
        for name in &self.workbook.names {
            if let Some(id) = name.sheet.as_ref().filter(|id| !self.sheets.contains_key(*id)) {
                let message =
                    format!("the name `{}` is for a sheet `{id}` that is not there", name.name);
                found.push(problem(WORKBOOK, message));
            }
        }
        for (id, table) in &self.tables {
            let file = format!("tables/{id}.json");
            match table.range.parse::<SheetRange>() {
                Err(e) => found.push(problem(&file, e.to_string())),
                Ok(at) if !titles.contains_key(&fold(&at.sheet)) => {
                    found.push(problem(&file, format!("there is no sheet named `{}`", at.sheet)));
                }
                Ok(at) if at.range.cols() as usize != table.columns.len() => {
                    let (names, cols) = (table.columns.len(), at.range.cols());
                    let message =
                        format!("the table names {names} columns, and its range has {cols}");
                    found.push(problem(&file, message));
                }
                Ok(at) if !has_data_row(at.range, table.totals) => {
                    let message = "the table needs a row between its header and its end";
                    found.push(problem(&file, message));
                }
                Ok(_) => {}
            }
        }
        let mut on_dashboards = BTreeSet::new();
        for (id, board) in &self.dashboards {
            let file = format!("dashboards/{id}.json");
            if !self.sheets.contains_key(id) {
                found.push(problem(&file, format!("there is no sheets/{id}.cells for it to show")));
            }
            for (i, _) in board.filters.iter().enumerate().filter(|(_, f)| f.known().is_none()) {
                let message = format!("filter {} cannot be read; it is kept", i + 1);
                found.push(problem(&file, message));
            }
            let mut ids = BTreeSet::new();
            for (i, item) in board.tiles.iter().enumerate() {
                let Some(tile) = item.known() else {
                    let message = format!("tile {} cannot be read; it is kept", i + 1);
                    found.push(problem(&file, message));
                    continue;
                };
                if !ids.insert(&tile.id) {
                    found.push(problem(&file, format!("two tiles have the id `{}`", tile.id)));
                }
                let TileKind::Chart { chart } = &tile.kind else { continue };
                on_dashboards.insert(chart);
                if !self.charts.contains_key(chart) {
                    let message = format!("the tile `{}` shows a chart that is not there", tile.id);
                    found.push(problem(&file, message));
                }
            }
        }
        for (id, data) in &self.data {
            let file = format!("data/{id}.json");
            if let Some(at) = &data.at {
                found.extend(Self::misplaced(&file, at, &titles));
            }
            let mut columns = BTreeSet::new();
            for column in &data.columns {
                if !columns.insert(fold(&column.name)) {
                    let message = format!("two columns have the name `{}`", column.name);
                    found.push(problem(&file, message));
                }
            }
        }
        for (id, pivot) in &self.pivots {
            let file = format!("pivots/{id}.json");
            found.extend(Self::misplaced(&file, &pivot.at, &titles));
            let Some(columns) = self.columns_of(&pivot.source) else {
                let message =
                    format!("there is no table or linked source named `{}`", pivot.source);
                found.push(problem(&file, message));
                continue;
            };
            for used in pivot.uses() {
                if !columns.iter().any(|column| fold(column) == fold(used)) {
                    let message = format!("`{}` has no column `{used}`", pivot.source);
                    found.push(problem(&file, message));
                }
            }
        }
        for (id, chart) in &self.charts {
            if chart.place.is_none() && !on_dashboards.contains(id) {
                let message = "the chart has no `place` and no dashboard shows it";
                found.push(problem(&format!("charts/{id}.json"), message));
            }
        }
        // Names, tables, linked sources and pivots share one set of names, each limited name in its
        // own sheet's.
        let mut names = HashMap::new();
        let defined = self.workbook.names.iter().map(|n| (WORKBOOK.to_string(), &n.name, &n.sheet));
        let tables =
            self.tables.iter().map(|(id, t)| (format!("tables/{id}.json"), &t.name, &None));
        let data = self.data.iter().map(|(id, d)| (format!("data/{id}.json"), &d.name, &None));
        let pivots =
            self.pivots.iter().map(|(id, p)| (format!("pivots/{id}.json"), &p.name, &None));
        for (file, name, sheet) in defined.chain(tables).chain(data).chain(pivots) {
            if !is_name(name) {
                found.push(problem(&file, format!("Excel does not allow the name `{name}`")));
            }
            if names.insert((fold(name), sheet), ()).is_some() {
                found.push(problem(&file, format!("the name `{name}` is used twice")));
            }
        }
        found
    }

    /// The columns of a table or a linked source, by its name.
    pub fn columns_of(&self, source: &str) -> Option<Vec<&str>> {
        let is_it = |name: &str| fold(name) == fold(source);
        if let Some(table) = self.tables.values().find(|t| is_it(&t.name)) {
            return Some(table.columns.iter().map(String::as_str).collect());
        }
        let data = self.data.values().find(|d| is_it(&d.name))?;
        Some(data.columns.iter().map(|c| c.name.as_str()).collect())
    }

    /// What is wrong with the cell that a linked source or a pivot starts at.
    fn misplaced(file: &str, at: &str, titles: &HashMap<String, &str>) -> Option<FileProblem> {
        match at.parse::<SheetRange>() {
            Err(e) => Some(problem(file, e.to_string())),
            Ok(place) if !titles.contains_key(&fold(&place.sheet)) => {
                Some(problem(file, format!("there is no sheet named `{}`", place.sheet)))
            }
            Ok(place) if place.range.rows() != 1 || place.range.cols() != 1 => {
                Some(problem(file, format!("`{at}` is not one cell")))
            }
            Ok(_) => None,
        }
    }

    /// The name of a sheet as formulas use it. A sheet without one goes by its id.
    pub fn sheet_name<'a>(&'a self, id: &'a str) -> &'a str {
        self.sheets.get(id).map(|s| s.cells.name.as_str()).filter(|n| !n.is_empty()).unwrap_or(id)
    }

    /// The ids of the sheets in order: as the workbook lists them, then any it does not list.
    pub fn sheet_order(&self) -> Vec<&str> {
        let mut order: Vec<&str> = Vec::new();
        let listed = self.workbook.sheets.iter().map(|entry| &entry.id);
        for id in listed.chain(self.sheets.keys()) {
            if self.sheets.contains_key(id) && !order.contains(&id.as_str()) {
                order.push(id);
            }
        }
        order
    }

    /// What the calculation engine is given. The position of a sheet is its place in
    /// [`Self::sheet_order`].
    ///
    /// What does not fit together never keeps the rest from calculating. A table whose range is on no
    /// sheet, has other columns or has no row of data is left out, and so is a name for a sheet that
    /// is not there. Of two sheets, names or tables with one name, the first has it. A sheet that is
    /// left without a name gets one that no formula uses.
    pub fn calc(&self) -> CalcBook {
        let order = self.sheet_order();
        let position = |id: &str| order.iter().position(|o| *o == id).map(|i| i as u32);
        let mut by_name: HashMap<String, u32> = HashMap::new();
        for (i, id) in (0..).zip(&order) {
            by_name.entry(fold(self.sheet_name(id))).or_insert(i);
        }
        let title = |i: u32, id: &str| {
            let name = self.sheet_name(id);
            if is_sheet_name(name) && by_name[&fold(name)] == i {
                return name.to_string();
            }
            let mut spare = format!("(sheet {})", i + 1);
            while by_name.contains_key(&spare) {
                spare.insert(0, '(');
            }
            spare
        };
        let mut book = CalcBook {
            sheets: (0..)
                .zip(&order)
                .map(|(i, id)| {
                    let sheet = &self.sheets[*id].cells;
                    let bands = self.sheets[*id].settings.rows.iter().filter_map(Band::rows);
                    let bands: Vec<_> = bands.collect();
                    CalcSheet {
                        name: title(i, id),
                        cells: sheet
                            .expand()
                            .into_iter()
                            .map(|(pos, cell)| (pos, cell.content.input()))
                            .collect(),
                        unknown: sheet.unused_runs().into_values().collect(),
                        hidden_rows: hidden_lines(&bands),
                        filtered_rows: filtered_lines(&bands),
                    }
                })
                .collect(),
            names: self
                .workbook
                .names
                .iter()
                .filter_map(|n| {
                    let sheet = match &n.sheet {
                        Some(id) => Some(position(id)?),
                        None => None,
                    };
                    let formula = name_formula(&n.refers_to);
                    Some(CalcName { name: n.name.clone(), formula, sheet })
                })
                .collect(),
            tables: self
                .tables
                .values()
                .filter_map(|t| {
                    let at: SheetRange = t.range.parse().ok()?;
                    let sheet = *by_name.get(&fold(&at.sheet))?;
                    Some(CalcTable {
                        name: t.name.clone(),
                        range: RangeRef { sheet, range: at.range },
                        columns: t.columns.clone(),
                        totals: t.totals,
                    })
                })
                .collect(),
            timezone: None,
        };
        book.drop_misfits();
        book
    }

    /// What to change in a folder so that it holds this workbook. A file that already says the same
    /// is left as it is, however it was typed.
    ///
    /// `previous` is the files this workbook was read from, with every save since. It is not the
    /// folder as it happens to be now: a file that someone else added there would look like one that
    /// this workbook took away. Read such files in first.
    pub fn save(&self, previous: &Files) -> Changes {
        let mut save = Save { previous, changes: Changes::default(), kept: BTreeSet::new() };
        save.json(WORKBOOK.into(), &self.workbook, None);
        save.json(STYLES.into(), &self.styles, Some(&Styles::default()));
        for (id, sheet) in &self.sheets {
            let file = format!("sheets/{id}.cells");
            if !is_id(id) {
                save.changes.blocked.insert(file);
                continue;
            }
            let old = previous.get(&file);
            if old.is_none_or(|text| SheetCells::read(text).0 != sheet.cells) {
                let text = sheet.cells.write(old.map(String::as_str));
                // Only the ids that a new row gets on its way to the file may differ.
                if old != Some(&text) {
                    save.changes.write.insert(file.clone(), text);
                }
            }
            save.kept.insert(file);
            let file = format!("sheets/{id}.json");
            if self.loose_settings.contains_key(id) {
                // The sheet did not take them up, so they are not its to replace.
                save.changes.blocked.insert(file.clone());
                save.kept.insert(file);
                continue;
            }
            save.json(file, &sheet.settings, Some(&SheetSettings::default()));
        }
        for (id, settings) in &self.loose_settings {
            if !self.sheets.contains_key(id) {
                save.json(format!("sheets/{id}.json"), settings, None);
            }
        }
        save.folder("tables", &self.tables);
        save.folder("charts", &self.charts);
        save.folder("dashboards", &self.dashboards);
        save.folder("data", &self.data);
        save.folder("pivots", &self.pivots);
        save.folder("scenarios", &self.scenarios);
        save.folder("walkthroughs", &self.walkthroughs);
        save.folder("comments", &self.comments);
        save.folder("suggestions", &self.suggestions);
        save.folder("publish", &self.published);

        let Save { mut changes, kept, .. } = save;
        // A file goes only when it was understood, so its content really was taken away.
        let gone = previous.iter().filter(|(file, _)| !kept.contains(*file));
        changes.remove =
            gone.filter(|(file, text)| reads(file, text)).map(|(f, _)| f.clone()).collect();
        changes
    }
}

struct Save<'a> {
    previous: &'a Files,
    changes: Changes,
    /// Every file this workbook has, changed or not.
    kept: BTreeSet<String>,
}

impl Save<'_> {
    fn folder<T: Serialize + DeserializeOwned + PartialEq>(
        &mut self,
        folder: &str,
        items: &BTreeMap<String, T>,
    ) {
        for (id, item) in items {
            self.json(format!("{folder}/{id}.json"), item, None);
        }
    }

    /// Saves one file. One that is not there yet is not made for `nothing`, its empty value.
    fn json<T: Serialize + DeserializeOwned + PartialEq>(
        &mut self,
        file: String,
        value: &T,
        nothing: Option<&T>,
    ) {
        let is_nothing = nothing == Some(value);
        match self.previous.get(&file).map(|text| parse::<T>(&file, text)) {
            Some(Ok(old)) if old == *value => {}
            None if is_nothing => {}
            Some(Err(_)) => {
                // It read as nothing, so only a real value is a change.
                if !is_nothing {
                    self.changes.blocked.insert(file.clone());
                }
            }
            _ => {
                let old = self.previous.get(&file);
                match file_text(value, old.map(String::as_str)) {
                    // Never write what could not be read again.
                    Ok(text) if place(&file).is_some() && parse::<T>(&file, &text).is_ok() => {
                        if old != Some(&text) {
                            self.changes.write.insert(file.clone(), text);
                        }
                    }
                    _ => {
                        self.changes.blocked.insert(file.clone());
                    }
                }
            }
        }
        self.kept.insert(file);
    }
}

/// What a path inside the folder holds, with its id.
enum Place<'a> {
    Workbook,
    Styles,
    Cells(&'a str),
    Settings(&'a str),
    Table(&'a str),
    Chart(&'a str),
    Dashboard(&'a str),
    Data(&'a str),
    Pivot(&'a str),
    Scenario(&'a str),
    Walkthrough(&'a str),
    Thread(&'a str),
    Suggestion(&'a str),
    Published(&'a str),
}

fn place(file: &str) -> Option<Place<'_>> {
    match file {
        WORKBOOK => return Some(Place::Workbook),
        STYLES => return Some(Place::Styles),
        _ => {}
    }
    let (folder, name) = file.split_once('/')?;
    let (id, extension) = name.rsplit_once('.')?;
    if !is_id(id) {
        return None;
    }
    Some(match (folder, extension) {
        ("sheets", "cells") => Place::Cells(id),
        ("sheets", "json") => Place::Settings(id),
        ("tables", "json") => Place::Table(id),
        ("charts", "json") => Place::Chart(id),
        ("dashboards", "json") => Place::Dashboard(id),
        ("data", "json") => Place::Data(id),
        ("pivots", "json") => Place::Pivot(id),
        ("scenarios", "json") => Place::Scenario(id),
        ("walkthroughs", "json") => Place::Walkthrough(id),
        ("comments", "json") => Place::Thread(id),
        ("suggestions", "json") => Place::Suggestion(id),
        ("publish", "json") => Place::Published(id),
        _ => return None,
    })
}

/// Whether a file is a published range as CSV.
fn is_copy(file: &str) -> bool {
    let name = file.strip_prefix("publish/").and_then(|name| name.strip_suffix(".csv"));
    name.is_some_and(is_id)
}

/// Whether a file is one this version knows and can read.
fn reads(file: &str, text: &str) -> bool {
    match place(file) {
        None => false,
        Some(Place::Workbook) => parse::<WorkbookFile>(file, text).is_ok(),
        Some(Place::Styles) => parse::<Styles>(file, text).is_ok(),
        Some(Place::Cells(_)) => true,
        Some(Place::Settings(_)) => parse::<SheetSettings>(file, text).is_ok(),
        Some(Place::Table(_)) => parse::<Table>(file, text).is_ok(),
        Some(Place::Chart(_)) => parse::<Chart>(file, text).is_ok(),
        Some(Place::Dashboard(_)) => parse::<Dashboard>(file, text).is_ok(),
        Some(Place::Data(_)) => parse::<DataSource>(file, text).is_ok(),
        Some(Place::Pivot(_)) => parse::<Pivot>(file, text).is_ok(),
        Some(Place::Scenario(_)) => parse::<Scenario>(file, text).is_ok(),
        Some(Place::Thread(_)) => parse::<Thread>(file, text).is_ok(),
        Some(Place::Suggestion(_)) => parse::<Suggestion>(file, text).is_ok(),
        Some(Place::Walkthrough(_)) => parse::<Walkthrough>(file, text).is_ok(),
        Some(Place::Published(_)) => parse::<PublishedRange>(file, text).is_ok(),
    }
}

/// Whether Windows keeps this name for a device, whatever the ending. No new file gets it on any system,
/// so that a workbook opens on all of them.
pub fn kept_by_windows(id: &str) -> bool {
    let port = id.strip_prefix("com").or_else(|| id.strip_prefix("lpt"));
    let numbered = port.is_some_and(|n| matches!(n.as_bytes(), [b'1'..=b'9']));
    numbered || ["con", "prn", "aux", "nul"].contains(&id)
}

/// Whether a text can be the id of a sheet, a chart or anything else with a file of its own.
pub fn is_id(text: &str) -> bool {
    let plain = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    text.len() <= 64
        && text.bytes().next().is_some_and(plain)
        && text.bytes().all(|b| plain(b) || b == b'-')
}

fn problem(file: &str, message: impl Into<String>) -> FileProblem {
    FileProblem { file: file.to_string(), line: None, message: message.into() }
}

fn insert<T>(items: &mut BTreeMap<String, T>, id: &str, item: T) {
    items.insert(id.to_string(), item);
}

fn parse<T: DeserializeOwned>(file: &str, text: &str) -> Result<T, FileProblem> {
    read_json(text).map_err(|e| {
        let line = Some(e.line()).filter(|line| *line > 0);
        // The error ends with its place, which the problem already gives.
        let message = e.to_string();
        let message = message.split(" at line ").next().unwrap_or_default().to_string();
        FileProblem { file: file.to_string(), line, message }
    })
}
