//! What a person changed in an Excel file that was exported from here: the file as it was exported and
//! as it came back are both read, and only what differs between the two readings counts. What an export
//! or Excel itself writes in another way is then no change.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::hash::{DefaultHasher, Hash, Hasher};

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use sheet_kit::SheetKit;
use sheet_live::page::Axis;
use sheet_live::{Draft, Files, NoCalc, Refused, Session};
use sheet_model::address::col_name;
use sheet_model::book::Book;
use sheet_model::cells::{CellLine, Cells, Content, SheetCells};
use sheet_model::files::{Chart, Conditional, DefinedName, Item, SheetSettings, Status};
use sheet_model::formula::rename_sheets;
use sheet_model::functions::is_function;
use sheet_model::link;
use sheet_model::numfmt::plain_code;
use sheet_model::reference::{SheetRange, quoted};
use sheet_model::style::Vertical;
use sheet_model::{
    BUILTIN_FORMATS, CellPos, CellRange, CellStyle, Color, Date, ErrorCode, MAX_COLS, MAX_ROWS,
};
use sheet_trace::parse::{Area, Kind, Sheets, TableRef, parse};
use yrs::{Doc, Transact};

use crate::align::{Line, Shift, align, alike};
use crate::remarks;
use crate::{Import, formula};

/// What changed in a cell. Its place and its formula are those of the file as it was exported.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Edit {
    pub content: Option<Content>,
    /// The code of its number format.
    pub format: Option<String>,
    /// The fields of its look, and null for one that is gone.
    pub look: Map<String, Value>,
    /// Whether nothing is left of the cell, its look included.
    pub is_gone: bool,
}

/// A sheet that is new in the file.
#[derive(Clone, Debug)]
pub struct NewSheet {
    pub name: String,
    /// Their formats and styles are those of `Edits::styles`.
    pub cells: SheetCells,
}

/// Rows or columns that were put between others, which a suggestion cannot do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Added {
    pub sheet: String,
    /// The rows or columns in the file, such as `5:6` or `C`.
    pub lines: String,
    /// Which one of the workbook they stand before.
    pub before: String,
    /// What they hold, as lines of a `.cells` file with the addresses of the Excel file.
    pub cells: Vec<String>,
    /// How many cells more there are than those listed.
    pub more: usize,
}

/// Something that somebody wrote on a cell in Excel. On rows, columns and sheets that are new, the
/// address is the one in the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Remark {
    pub cell: String,
    pub author: String,
    pub text: String,
}

#[derive(Debug, Default)]
pub struct Edits {
    /// By the name of the sheet as it was exported.
    pub cells: BTreeMap<String, BTreeMap<CellPos, Edit>>,
    pub sheets: Vec<NewSheet>,
    /// The formats and styles that new sheets use.
    pub styles: sheet_model::files::Styles,
    /// New names, and those that stand for something else now.
    pub names: Vec<DefinedName>,
    pub added: Vec<Added>,
    pub remarks: Vec<Remark>,
    /// What changed and is not among these, a sentence each.
    pub notes: Vec<String>,
}

impl Edits {
    pub fn is_empty(&self) -> bool {
        self.cells.is_empty() && self.sheets.is_empty() && self.names.is_empty()
    }
}

/// A sheet that is in both files.
struct Pair {
    /// Its ids in the two workbooks.
    was: String,
    now: String,
    rows: Shift,
    cols: Shift,
}

impl Pair {
    /// Whether a cell of the file is in a row or a column that was put in.
    fn is_added(&self, at: CellPos) -> bool {
        let among =
            |list: &[(u32, u32)], n: u32| list.iter().any(|(a, k)| (*a..a + k).contains(&n));
        among(&self.rows.added, at.row) || among(&self.cols.added, at.col)
    }
}

/// Compares a file as it was exported, `was`, with the same file as it came back.
pub fn edits(was: &Import, now: &Import, kit: &SheetKit) -> Result<Edits, Refused> {
    let mut out = Edits::default();
    // What could not be read of the file, when it is not from the export.
    // An input that was changed there differs from what was exported, which is no news.
    let is_new = |note: &&String| !was.notes.contains(note) && now.of_base.as_ref() != Some(*note);
    // A filter that is only out of date with its rows was not left out by anyone.
    let is_stale =
        |note: &&String| note.starts_with(crate::workbook::FILTERS) && was.filters == now.filters;
    let new = now.notes.iter().filter(is_new).filter(|note| !is_stale(note));
    out.notes.extend(new.cloned());
    let mut pairs = pairs(was, now, &mut out.notes);
    let mut edited = now.book.clone();
    call_back(&mut edited, &was.book, &pairs);

    let (doc, mut session) = opened(&crate::live(&was.book), kit);
    for pair in &mut pairs {
        shifts((was, now), &edited, pair, &mut out.notes);
        let (id, rows, cols) = (pair.was.clone(), pair.rows.clone(), pair.cols.clone());
        let moved = change(&doc, &mut session, |draft| {
            shift(draft, &id, Axis::Row, &rows)?;
            shift(draft, &id, Axis::Col, &cols)
        });
        if let Err(Refused(why)) = moved {
            out.notes.push(format!(
                "Rows or columns were added to {} or removed from it, and what else changed there cannot \
                 be told: {why}",
                quoted(was.book.sheet_name(&pair.was))
            ));
            (pair.rows, pair.cols) = Default::default();
        }
    }

    // Now both have the same cells in the same places, apart from what was changed in them.
    let looks = Looked { kit, was: &was.book, now: &now.book };
    let mut found: BTreeMap<String, BTreeMap<CellPos, Edit>> = BTreeMap::new();
    let mut cut = Vec::new();
    let mut reach = Reach::new(was, &edited, &pairs);
    let mut left_out: BTreeMap<Gap, Vec<String>> = BTreeMap::new();
    let mut names = names(&session, &edited, &pairs, &mut out.notes);
    // One name can read another, so this goes on until none is left out any more.
    loop {
        let before = names.len();
        names.retain(|name| {
            let is_cut = broken(&name.refers_to) > 0;
            // As the file and as the workbook as it was know the sheet that it belongs to.
            let on = name.sheet.as_deref().map(|id| match id.strip_prefix(NEW) {
                Some(id) => edited.sheet_name(id).to_lowercase(),
                None => was.book.sheet_name(id).to_lowercase(),
            });
            let on = on.unwrap_or_default();
            let gap = reach.gap(&format!("={}", name.refers_to.trim_start_matches('=')), &on, None);
            if is_cut {
                cut.push(name.name.clone());
            } else if let Some(gap) = gap {
                left_out.entry(gap).or_default().push(name.name.clone());
            } else {
                return true;
            }
            let known = &session.book().workbook.names;
            let is_it = |own: &DefinedName| {
                own.sheet == name.sheet && own.name.to_lowercase() == name.name.to_lowercase()
            };
            if !known.iter().any(is_it) {
                reach.left_out.insert((on, name.name.to_lowercase()));
            }
            false
        });
        if names.len() == before {
            break;
        }
    }
    let mut linked = Vec::new();
    for pair in &pairs {
        let old = session.files().sheets[&pair.was].expand();
        let new = edited.sheets[&pair.now].cells.expand();
        out.added.extend(added(pair, was, &new));
        let new_ones = now.pivots.get(&pair.now).into_iter().flatten().filter(|(name, _)| {
            !was.pivots.get(&pair.was).is_some_and(|old| old.iter().any(|(own, _)| own == name))
        });
        for (name, range) in new_ones {
            out.notes.push(format!(
                "The PivotTable {name} was made in Excel at {}!{range}. It comes as the values it shows.",
                quoted(was.book.sheet_name(&pair.was))
            ));
        }
        let cells: BTreeSet<CellPos> = old.keys().chain(new.keys()).copied().collect();
        let merges = &edited.sheets[&pair.now].settings.merges;
        // Cells under a merged one show nothing, and not every program keeps how they look.
        // When it moved, the old place of a pivot is known where nothing else did.
        let is_moved = pair.rows != Shift::default() || pair.cols != Shift::default();
        let (old_pivots, pivots) = pivots(was, now, pair);
        let is_filled = |at: CellPos| is_in(&pivots, at) || !is_moved && is_in(&old_pivots, at);
        let is_under =
            |at: CellPos| merges.iter().any(|range| range.contains(at) && range.start != at);
        let leads = |cells: &Cells, at| cells.get(at).and_then(link::of);
        if cells.iter().any(|at| !pair.is_added(*at) && leads(&old, at) != leads(&new, at)) {
            linked.push(quoted(was.book.sheet_name(&pair.was)));
        }
        let own = cells.into_iter().filter(|at| !pair.is_added(*at)).filter_map(|at| {
            let mut edit = looks.edit(old.get(&at), new.get(&at));
            if edit != Edit::default() && !new.contains_key(&at) {
                edit.is_gone = true;
            }
            if is_filled(at) {
                return None;
            }
            if edit != Edit::default() && is_under(at) {
                edit = Edit { content: edit.content, ..Edit::default() };
            }
            (edit != Edit::default()).then_some((at, edit))
        });
        let mut own: BTreeMap<CellPos, Edit> = own.collect();
        // The sheet or the cells they read are only gone in the file.
        own.retain(|at, edit| {
            let Some(Content::Formula(formula)) = &edit.content else { return true };
            let before = match old.get(at).map(|line| &line.content) {
                Some(Content::Formula(before)) => broken(before),
                _ => 0,
            };
            if broken(formula) > before {
                cut.push(format!("{}!{at}", quoted(was.book.sheet_name(&pair.was))));
                edit.content = None;
            } else if let Some(gap) = reach.gap(formula, was.book.sheet_name(&pair.was), Some(*at))
            {
                let at = format!("{}!{at}", quoted(was.book.sheet_name(&pair.was)));
                left_out.entry(gap).or_default().push(at);
                edit.content = None;
            }
            *edit != Edit::default()
        });
        found.insert(pair.was.clone(), own);
    }
    if !cut.is_empty() {
        out.notes.push(format!(
            "Formulas and names that lost what they read in Excel show #REF! there. They are not \
             suggested: {}.",
            crate::workbook::some(&cut)
        ));
    }
    let fresh: Vec<String> = {
        let known: BTreeSet<&str> = pairs.iter().map(|pair| pair.now.as_str()).collect();
        let all = edited.workbook.sheets.iter().map(|own| own.id.clone());
        all.filter(|id| !known.contains(id.as_str())).collect()
    };
    for id in &fresh {
        let cells = &mut edited.sheets.get_mut(id).expect("it is listed").cells;
        let name = cells.name.clone();
        // Every cell by itself, because a filled formula reads something else in each.
        let mut all = cells.expand();
        let mut is_whole = true;
        for (at, line) in all.iter_mut() {
            let Content::Formula(formula) = &line.content else { continue };
            if let Some(gap) = reach.gap(formula, &name, Some(*at)) {
                left_out.entry(gap).or_default().push(format!("{}!{at}", quoted(&name)));
                // What reads it must not take it for nothing.
                line.content = Content::Error(ErrorCode::Ref);
                is_whole = false;
            }
        }
        if !is_whole {
            cells.cells = all;
        }
    }
    for (gap, all) in &left_out {
        let why = match gap {
            Gap::Seam => "end where rows or columns were removed in Excel, which stay here",
            Gap::Table => "read a table or a column of one that has this name only in Excel",
            Gap::Name => "read a name that is left out",
            Gap::Gone => "read a sheet that is not in the file",
            Gap::Sheets => {
                "read several sheets at once, and sheets, rows or columns were added, removed or moved"
            }
        };
        out.notes.push(format!(
            "Formulas and names that {why}, are not suggested: {}.",
            crate::workbook::some(all)
        ));
    }
    if !linked.is_empty() {
        out.notes.push(format!(
            "Links changed in Excel on {}, which is not suggested.",
            crate::workbook::some(&linked)
        ));
    }
    others(&session, &edited, &pairs, &mut out.notes);
    // By what the files say, since a filter that is not up to date with its rows is left out here.
    let changed = now.book.tables.values().map(|own| &own.name).filter(|name| {
        let name = name.to_lowercase();
        let is_old = was.book.tables.values().any(|own| own.name.to_lowercase() == name);
        is_old && was.filters.get(&name) != now.filters.get(&name)
    });
    let changed: Vec<String> = changed.cloned().collect();
    if !changed.is_empty() {
        out.notes.push(format!(
            "Filters changed in Excel on {}, which is not suggested.",
            crate::workbook::some(&changed)
        ));
    }
    if scenarios(was, now, &pairs) {
        out.notes.push("Scenarios changed in Excel, which is not suggested.".into());
    }
    remarks((was, now), &edited, &pairs, &mut out);

    // The formulas are written for the rows as they are in the file, so they go where the old ones
    // are, and follow as the added rows are taken out again and the removed ones put back.
    let mut ids = Vec::new();
    change(&doc, &mut session, |draft| {
        for (id, edits) in &found {
            let sheet = draft.sheet(id).expect("it was compared");
            for (at, edit) in edits {
                if let Some(content) = &edit.content {
                    sheet.put(*at, Some(CellLine::new(content.clone())));
                }
            }
        }
        for id in &fresh {
            let own = &edited.sheets[id].cells;
            let new = draft.add_sheet(&own.name)?;
            draft.set_sheet(&new, own.clone());
            for name in &mut names {
                if name.sheet.as_deref().and_then(|own| own.strip_prefix(NEW)) == Some(id) {
                    name.sheet = Some(new.clone());
                }
            }
            ids.push((id.clone(), new));
        }
        if !names.is_empty() {
            let list: Result<Vec<Value>, _> = names.iter().map(serde_json::to_value).collect();
            let list = list.map_err(|why| Refused(why.to_string()))?;
            draft.book.insert("names".into(), list.into());
        }
        Ok(())
    })?;
    // A step of its own, because only sheets that are there already follow.
    change(&doc, &mut session, |draft| {
        for pair in &pairs {
            shift(draft, &pair.was, Axis::Row, &back(&pair.rows))?;
            shift(draft, &pair.was, Axis::Col, &back(&pair.cols))?;
        }
        Ok(())
    })?;

    let mut lost = Vec::new();
    for pair in &pairs {
        let name = was.book.sheet_name(&pair.was).to_string();
        let old = &session.files().sheets[&pair.was];
        let mut cells = BTreeMap::new();
        for (at, mut edit) in found.remove(&pair.was).unwrap_or_default() {
            let Some(home) = home(pair, at) else { continue };
            if let Some(Content::Formula(before)) = &edit.content {
                let line = old.at(home).map(|line| line.content);
                match line {
                    Some(Content::Formula(own)) if broken(&own) > broken(before) => {
                        lost.push(format!("{}!{home}", quoted(&name)));
                        continue;
                    }
                    line => edit.content = line,
                }
            }
            cells.insert(home, edit);
        }
        if !cells.is_empty() {
            out.cells.insert(name, cells);
        }
    }
    for (id, new) in &ids {
        let mut cells = session.files().sheets[new].clone();
        let own = &edited.sheets[id];
        let (before, mut all) = (own.cells.expand(), cells.expand());
        let mut is_whole = true;
        for (at, line) in all.iter_mut() {
            let before = before.get(at).map(|line| &line.content);
            if let (Content::Formula(now), Some(Content::Formula(before))) = (&line.content, before)
                && broken(now) > broken(before)
            {
                lost.push(format!("{}!{at}", quoted(&own.cells.name)));
                line.content = Content::Error(ErrorCode::Ref);
                is_whole = false;
            }
        }
        if !is_whole {
            cells.cells = all;
        }
        out.sheets.push(NewSheet { name: cells.name.clone(), cells });
        let left = beside(&own.settings);
        if !left.is_empty() {
            out.notes.push(format!(
                "Of the new sheet {}, only the cells are suggested, and not its {}.",
                own.cells.name,
                left.join(", ")
            ));
        }
    }
    out.styles = now.book.styles.clone();
    out.names = session
        .files()
        .book
        .get("names")
        .filter(|_| !names.is_empty())
        .and_then(|list| serde_json::from_value(list.clone()).ok())
        .unwrap_or_default();
    out.names.retain(|name| {
        let is_whole = broken(&name.refers_to) == 0;
        if !is_whole {
            lost.push(name.name.clone());
        }
        is_whole
    });
    if !lost.is_empty() {
        out.notes.push(format!(
            "Formulas and names that read the added rows or columns are not suggested: {}.",
            crate::workbook::some(&lost)
        ));
    }
    // Sheets go by the names they had.
    for name in &mut out.names {
        name.sheet = name.sheet.take().map(|id| {
            let new = out.sheets.iter().zip(&ids).find(|(_, (_, own))| *own == id);
            new.map_or_else(|| was.book.sheet_name(&id).to_string(), |(own, _)| own.name.clone())
        });
    }
    Ok(out)
}

/// Why a formula of the file cannot stand in the workbook.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Gap {
    Seam,
    Table,
    Name,
    Gone,
    Sheets,
}

/// What formulas of the edited file can read there and not in the workbook.
struct Reach {
    /// Where rows and columns were removed, as the ones that stand after them now, by the sheet's name in
    /// small letters. A range that ends there may have been longer.
    seams: HashMap<String, [Vec<u32>; 2]>,
    /// The tables of the file by their sheet and name, all in small letters, with the columns that they
    /// have only there, or none for a table that is new itself.
    tables: Vec<(SheetRange, String, Option<BTreeSet<String>>)>,
    /// Every name of the file by the sheet it belongs to, or by nothing, all in small letters.
    names: BTreeSet<(String, String)>,
    /// The sheets of the file and of the workbook, in small letters.
    sheets: BTreeSet<String>,
    /// The new ones that are left out.
    left_out: BTreeSet<(String, String)>,
    /// Whether sheets, or rows and columns in them, came, went or moved. A formula over several sheets
    /// would read something else here then.
    is_moved: bool,
}

impl Reach {
    fn new(was: &Import, edited: &Book, pairs: &[Pair]) -> Self {
        let seams = pairs.iter().map(|pair| {
            let name = was.book.sheet_name(&pair.was).to_lowercase();
            (name, [seams(&pair.rows), seams(&pair.cols)])
        });
        let names = edited.workbook.names.iter().map(|own| {
            let on = own.sheet.as_ref().map(|id| edited.sheet_name(id).to_lowercase());
            (on.unwrap_or_default(), own.name.to_lowercase())
        });
        let lower = |list: &[String]| -> BTreeSet<String> {
            list.iter().map(|name| name.to_lowercase()).collect()
        };
        let tables = edited.tables.values().filter_map(|own| {
            let mut range: SheetRange = own.range.parse().ok()?;
            range.sheet = range.sheet.to_lowercase();
            let name = own.name.to_lowercase();
            let old = was.book.tables.values().find(|old| old.name.to_lowercase() == name);
            let new = old.map(|old| &lower(&own.columns) - &lower(&old.columns));
            Some((range, name, new))
        });
        let places = was.book.workbook.sheets.iter().map(|own| {
            let pair = pairs.iter().find(|pair| pair.was == own.id);
            pair.map(|pair| pair.now.as_str())
        });
        let now = edited.workbook.sheets.iter().map(|own| Some(own.id.as_str()));
        let is_still =
            |pair: &Pair| [&pair.rows, &pair.cols].iter().all(|s| **s == Shift::default());
        let is_moved = !places.eq(now) || !pairs.iter().all(is_still);
        Self {
            seams: seams.collect(),
            tables: tables.collect(),
            names: names.collect(),
            sheets: [edited, &was.book]
                .into_iter()
                .flat_map(|book| {
                    book.workbook.sheets.iter().map(|own| book.sheet_name(&own.id).to_lowercase())
                })
                .collect(),
            left_out: BTreeSet::new(),
            is_moved,
        }
    }

    /// Why a formula cannot stand in the workbook, if it cannot. A name stands in no cell.
    fn gap(&self, formula: &str, sheet: &str, at: Option<CellPos>) -> Option<Gap> {
        let read = parse(formula).ok()?;
        let sheet = sheet.to_lowercase();
        let mut found = None;
        read.each_free(&mut |own| {
            let gap = match &own.kind {
                Kind::Table(own) => self.is_missing(own, &sheet, at).then_some(Gap::Table),
                Kind::Name { sheets: Some(on), .. } if on.external => None,
                Kind::Name { sheets, name } => {
                    let on = sheets.as_ref().map_or(sheet.as_str(), |on| &on.first);
                    let is_new = |(_, own, new): &(_, String, Option<_>)| {
                        sheets.is_none() && *own == name.to_lowercase() && new.is_none()
                    };
                    let is_left_out = self.is_left_out(name, on).then_some(Gap::Name);
                    self.tables.iter().any(is_new).then_some(Gap::Table).or(is_left_out)
                }
                // `RATE()` is Excel's own, whatever a name `Rate` stands for.
                Kind::Call { name, .. } if is_function(&name.to_uppercase()) => None,
                Kind::Call { name, .. } => self.is_left_out(name, &sheet).then_some(Gap::Name),
                Kind::Area(area) if area.sheets.as_ref().is_some_and(|on| on.last.is_some()) => {
                    self.is_moved.then_some(Gap::Sheets)
                }
                Kind::Area(area) if area.sheets.as_ref().is_some_and(|on| self.is_gone(on)) => {
                    Some(Gap::Gone)
                }
                // One cell can be what is left of a range, which its colon tells.
                Kind::Area(area)
                    if !area.is_cell()
                        || formula[own.span.clone()]
                            .rsplit('!')
                            .next()
                            .unwrap_or("")
                            .contains(':') =>
                {
                    self.ends_at_a_seam(area, &sheet).then_some(Gap::Seam)
                }
                _ => None,
            };
            found = found.or(gap);
        });
        found
    }

    fn is_gone(&self, on: &Sheets) -> bool {
        !on.external && !self.sheets.contains(&on.first.to_lowercase())
    }

    /// Whether a name is left out, as a formula on a sheet reads it: the sheet's own comes first.
    fn is_left_out(&self, name: &str, sheet: &str) -> bool {
        let own = (sheet.to_lowercase(), name.to_lowercase());
        let own = if self.names.contains(&own) { own } else { (String::new(), own.1) };
        self.left_out.contains(&own)
    }

    fn is_missing(&self, own: &TableRef, sheet: &str, at: Option<CellPos>) -> bool {
        let table = self.tables.iter().find(|(range, name, _)| match &own.table {
            Some(own) => own.to_lowercase() == *name,
            // Inside the table itself its name is left out.
            None => range.sheet == sheet && at.is_some_and(|at| range.range.contains(at)),
        });
        let mut columns = own.columns.iter().flat_map(|(a, b)| [a, b]);
        match table {
            Some((_, _, None)) => true,
            Some((_, _, Some(new))) => columns.any(|name| new.contains(&name.to_lowercase())),
            None => false,
        }
    }

    fn ends_at_a_seam(&self, area: &Area, sheet: &str) -> bool {
        let on = match &area.sheets {
            Some(on) if on.external => return false,
            Some(on) => on.first.to_lowercase(),
            None => sheet.to_string(),
        };
        let Some([rows, cols]) = self.seams.get(&on) else { return false };
        let range = area.range();
        // Whole columns are as long as before, whatever was removed from them.
        let ends = |seams: &[u32], from: u32, to: u32, most: u32| {
            (from, to) != (1, most) && seams.iter().any(|at| *at == from || *at == to + 1)
        };
        ends(rows, range.start.row, range.end.row, MAX_ROWS)
            || ends(cols, range.start.col, range.end.col, MAX_COLS)
    }
}

/// Where the removed rows or columns were, in the file as it is now.
fn seams(shift: &Shift) -> Vec<u32> {
    let mut out = Vec::new();
    let mut gone = 0;
    for (at, count) in &shift.removed {
        let mut n = at - gone;
        for (added, many) in &shift.added {
            // One that was put in at the same place can stand on either side.
            if *added == n {
                out.push(n);
            }
            if *added <= n {
                n += many;
            }
        }
        out.push(n);
        gone += count;
    }
    out
}

/// What a sheet has beside its cells, in words.
fn beside(settings: &SheetSettings) -> Vec<&'static str> {
    let has = [
        (
            !settings.columns.is_empty() || !settings.rows.is_empty(),
            "column widths and row heights",
        ),
        (!settings.merges.is_empty(), "merged cells"),
        (settings.freeze.is_some(), "frozen rows"),
        (!settings.validation.is_empty(), "data validation"),
        (!settings.conditional.is_empty(), "conditional formats"),
    ];
    has.into_iter().filter(|(is, _)| *is).map(|(_, what)| what).collect()
}

fn broken(formula: &str) -> usize {
    formula.matches("#REF!").count()
}

/// The sheets that are in both, by their name or else by the number that Excel gave them.
fn pairs(was: &Import, now: &Import, notes: &mut Vec<String>) -> Vec<Pair> {
    let list = |import: &Import| -> Vec<(String, String)> {
        let all = import.book.workbook.sheets.iter();
        all.map(|own| (own.id.clone(), import.book.sheet_name(&own.id).to_string())).collect()
    };
    let (old, mut new) = (list(was), list(now));
    let mut found = Vec::new();
    let mut left = Vec::new();
    let pair = |was: &str, now: String| Pair {
        was: was.to_string(),
        now,
        rows: Shift::default(),
        cols: Shift::default(),
    };
    for (id, name) in old {
        match new.iter().position(|(_, own)| own.eq_ignore_ascii_case(&name)) {
            Some(at) => found.push(pair(&id, new.remove(at).0)),
            None => left.push((id, name)),
        }
    }
    for (id, name) in left {
        let number = was.numbers.get(&id);
        // Some programs number the sheets again, so what they hold has to agree as well.
        let same = |(own, _): &(String, String)| {
            number.is_some()
                && now.numbers.get(own) == number
                && is_akin(&was.book.sheets[&id].cells, &now.book.sheets[own].cells)
        };
        match new.iter().position(same) {
            Some(at) => {
                let (own, called) = new.remove(at);
                notes.push(format!("The sheet {name} is called {called} in the file."));
                found.push(pair(&id, own));
            }
            None => notes.push(format!("The sheet {name} is not in the file any more.")),
        }
    }
    found
}

/// Whether two sheets hold enough of the same to be one and the same.
fn is_akin(a: &SheetCells, b: &SheetCells) -> bool {
    let (a, b) = (lines(&a.expand(), Axis::Row), lines(&b.expand(), Axis::Row));
    let all = |rows: Vec<Line>| {
        let mut all = rows.concat();
        all.sort_unstable();
        all
    };
    let (a, b) = (all(a), all(b));
    a.is_empty() || alike(&a, &b) >= 0.3
}

/// Gives sheets that were renamed in the file their old name again, in every formula as well.
fn call_back(book: &mut Book, old: &Book, pairs: &[Pair]) {
    let mut renamed: HashMap<String, String> = HashMap::new();
    for pair in pairs {
        let (was, now) = (old.sheet_name(&pair.was), book.sheet_name(&pair.now));
        if was != now {
            renamed.insert(now.to_lowercase(), was.to_string());
        }
    }
    if renamed.is_empty() {
        return;
    }
    let to = |formula: &str| {
        rename_sheets(formula, &[], |sheet| {
            Some(renamed.get(&sheet.to_lowercase()).cloned().unwrap_or_else(|| sheet.to_string()))
        })
    };
    for sheet in book.sheets.values_mut() {
        if let Some(name) = renamed.get(&sheet.cells.name.to_lowercase()) {
            sheet.cells.name.clone_from(name);
        }
        for line in sheet.cells.cells.values_mut() {
            if let Content::Formula(formula) = &mut line.content {
                *formula = to(formula);
            }
        }
    }
    for name in &mut book.workbook.names {
        name.refers_to = to(&name.refers_to);
    }
    for sheet in book.sheets.values_mut() {
        everywhere(&mut sheet.settings, &to);
    }
    for chart in book.charts.values_mut() {
        everywhere(chart, &to);
    }
    for table in book.tables.values_mut() {
        everywhere(table, &to);
    }
}

/// Changes every text in something that names sheets.
fn everywhere<T: Serialize + DeserializeOwned>(own: &mut T, to: &impl Fn(&str) -> String) {
    fn walk(value: &mut Value, to: &impl Fn(&str) -> String) {
        match value {
            Value::String(text) => *text = to(text),
            Value::Array(all) => all.iter_mut().for_each(|one| walk(one, to)),
            Value::Object(all) => all.values_mut().for_each(|one| walk(one, to)),
            _ => {}
        }
    }
    let read = serde_json::to_value(&*own).ok().and_then(|mut value| {
        walk(&mut value, to);
        serde_json::from_value(value).ok()
    });
    if let Some(read) = read {
        *own = read;
    }
}

/// A workbook of its own, where nothing is calculated.
pub(crate) fn opened(files: &Files, kit: &SheetKit) -> (Doc, Session) {
    let doc = Doc::new();
    let changes = sheet_live::Wire::changes(&Default::default(), &files.wire());
    sheet_live::wire::write(&mut doc.transact_mut(), &changes);
    let mut session = Session::new("excel", kit.clone(), Box::new(NoCalc::default()));
    session.sync(&doc);
    (doc, session)
}

fn change(
    doc: &Doc,
    session: &mut Session,
    work: impl FnOnce(&mut Draft) -> Result<(), Refused>,
) -> Result<(), Refused> {
    let version = session.version();
    session.edit(&mut doc.transact_mut(), &version, |_| Ok(Vec::new()), work).map(|_| ())
}

/// Takes out and puts in rows or columns.
fn shift(draft: &mut Draft, sheet: &str, axis: Axis, shift: &Shift) -> Result<(), Refused> {
    for (at, count) in shift.removed.iter().rev() {
        draft.remove_lines(sheet, axis, *at, at + count - 1)?;
    }
    for (at, count) in &shift.added {
        draft.insert_lines(sheet, axis, *at, *count)?;
    }
    Ok(())
}

/// What undoes a shift.
fn back(shift: &Shift) -> Shift {
    Shift { removed: shift.added.clone(), added: shift.removed.clone() }
}

/// The row or column of the workbook that is this one of the file, which was not put in.
fn back_home(shift: &Shift, n: u32) -> u32 {
    let before: u32 = shift.added.iter().filter(|(a, _)| *a < n).map(|(_, count)| count).sum();
    let mut n = n - before;
    for (a, count) in &shift.removed {
        if *a <= n {
            n += count;
        }
    }
    n
}

/// Where a cell of the file is in the workbook. A cell that was put in is nowhere.
fn home(pair: &Pair, at: CellPos) -> Option<CellPos> {
    if pair.is_added(at) {
        return None;
    }
    let (row, col) = (back_home(&pair.rows, at.row), back_home(&pair.cols, at.col));
    (row <= sheet_model::MAX_ROWS && col <= sheet_model::MAX_COLS).then(|| CellPos::new(row, col))
}

/// Finds the rows and columns that were added and removed.
fn shifts((was, now): (&Import, &Import), edited: &Book, pair: &mut Pair, notes: &mut Vec<String>) {
    let mut old = was.book.sheets[&pair.was].cells.expand();
    let mut new = edited.sheets[&pair.now].cells.expand();
    // A pivot with one more group is no added row.
    let (old_pivots, new_pivots) = pivots(was, now, pair);
    old.retain(|at, _| !is_in(&old_pivots, *at));
    new.retain(|at, _| !is_in(&new_pivots, *at));
    let name = quoted(was.book.sheet_name(&pair.was));
    for axis in [Axis::Row, Axis::Col] {
        let found = align(&lines(&old, axis), &lines(&new, axis));
        let Some(found) = found else {
            notes.push(format!(
                "{name} has many more or fewer lines than before, so its changes are listed by their \
                 place, and some may be cells that only moved."
            ));
            continue;
        };
        for (at, count) in &found.removed {
            notes.push(format!(
                "{} {} of {name} {} removed in Excel, which a suggestion cannot do.",
                if axis == Axis::Row { "Row" } else { "Column" },
                band(axis, *at, *count),
                if *count == 1 { "was" } else { "were" },
            ));
        }
        match axis {
            Axis::Row => pair.rows = found,
            Axis::Col => pair.cols = found,
        }
    }
}

/// The cells of the PivotTables that the export made and that are still there, before and now. Excel fills
/// them itself, with the captions above a pivot and with groups that came since.
fn pivots(was: &Import, now: &Import, pair: &Pair) -> (Vec<CellRange>, Vec<CellRange>) {
    let new = now.pivots.get(&pair.now).map(Vec::as_slice).unwrap_or_default();
    let both = was.pivots.get(&pair.was).into_iter().flatten().filter_map(|(name, old)| {
        new.iter().find(|(own, _)| own == name).map(|(_, range)| (*old, *range))
    });
    both.unzip()
}

fn is_in(ranges: &[CellRange], at: CellPos) -> bool {
    ranges.iter().any(|range| range.contains(at))
}

fn band(axis: Axis, at: u32, count: u32) -> String {
    let name = |n: u32| if axis == Axis::Row { n.to_string() } else { col_name(n) };
    match count {
        1 => name(at),
        _ => format!("{}:{}", name(at), name(at + count - 1)),
    }
}

/// What each row or column holds, whatever its place. Formulas follow what moves, so of them only
/// that they are there is compared.
fn lines(cells: &Cells, axis: Axis) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    for (at, line) in cells {
        let mut hasher = DefaultHasher::new();
        match &line.content {
            Content::Blank => continue,
            Content::Formula(_) => "=".hash(&mut hasher),
            content => format!("{content:?}").hash(&mut hasher),
        }
        let n = if axis == Axis::Row { at.row } else { at.col } as usize;
        if out.len() < n {
            out.resize(n, Line::new());
        }
        out[n - 1].push(hasher.finish());
    }
    out.iter_mut().for_each(|line| line.sort_unstable());
    out
}

/// The added rows and columns with what they hold.
fn added(pair: &Pair, was: &Import, cells: &Cells) -> Vec<Added> {
    const MOST: usize = 200;
    let sheet = was.book.sheet_name(&pair.was);
    let mut out = Vec::new();
    for (axis, list) in [(Axis::Row, &pair.rows.added), (Axis::Col, &pair.cols.added)] {
        for (at, count) in list {
            let is_in = |cell: &CellPos| {
                let n = if axis == Axis::Row { cell.row } else { cell.col };
                (*at..at + count).contains(&n)
            };
            let own =
                cells.iter().filter(|(cell, line)| is_in(cell) && line.content != Content::Blank);
            let plain = |(cell, line): (&CellPos, &CellLine)| {
                CellLine::new(line.content.clone()).text(*cell)
            };
            let shift = if axis == Axis::Row { &pair.rows } else { &pair.cols };
            // Another run may follow at once.
            let next = (at + count..).find(|n| !list.iter().any(|(a, k)| (*a..a + k).contains(n)));
            let next = back_home(shift, next.unwrap_or(at + count));
            out.push(Added {
                sheet: sheet.to_string(),
                lines: band(axis, *at, *count),
                before: band(axis, next, 1),
                more: own.clone().count().saturating_sub(MOST),
                cells: own.map(plain).take(MOST).collect(),
            });
        }
    }
    out
}

/// How cells look in the two files.
struct Looked<'a> {
    kit: &'a SheetKit,
    was: &'a Book,
    now: &'a Book,
}

impl Looked<'_> {
    fn edit(&self, old: Option<&CellLine>, new: Option<&CellLine>) -> Edit {
        let blank = CellLine::new(Content::Blank);
        let (old, new) = (old.unwrap_or(&blank), new.unwrap_or(&blank));
        let mut out = Edit::default();
        if !is_same(&old.content, &new.content) {
            out.content = Some(new.content.clone());
        }
        let (before, after) = (self.code(self.was, old), self.code(self.now, new));
        if plain_code(&before) != plain_code(&after) {
            out.format = Some(after);
        }
        // A role can come from a colour, which one kind of content takes for it and another does not.
        let is_formula = |line: &CellLine| matches!(line.content, Content::Formula(_));
        let (mut before, mut after) = (self.look(self.was, old), self.look(self.now, new));
        if is_formula(old) != is_formula(new) && new.content != Content::Blank {
            before.remove("color");
            after.remove("color");
        }
        let fields: BTreeSet<&String> = before.keys().chain(after.keys()).collect();
        for field in fields {
            let (old, new) = (before.get(field), after.get(field));
            if old != new {
                let mut value = new.cloned().unwrap_or(Value::Null);
                // Every side by itself, since a change to one leaves the others.
                if let (Some(Value::Object(old)), Value::Object(new)) = (old, &mut value) {
                    new.retain(|side, line| old.get(side) != Some(line));
                    for side in old.keys() {
                        if after[field].get(side).is_none() {
                            new.insert(side.clone(), Value::Null);
                        }
                    }
                }
                out.look.insert(field.clone(), value);
            }
        }
        out
    }

    fn code(&self, book: &Book, line: &CellLine) -> String {
        let name = match (&line.format, &line.content) {
            (Some(name), _) => name.as_str(),
            (None, Content::Date(date)) if date.has_time() => "datetime",
            (None, Content::Date(_)) => "date",
            _ => "general",
        };
        code(name, &book.styles.formats, self.kit).unwrap_or(name).to_string()
    }

    fn look(&self, book: &Book, line: &CellLine) -> Map<String, Value> {
        let mut style = line.role.map(|role| self.kit.role(role).clone()).unwrap_or_default();
        if let Some(own) = line.style.as_ref().and_then(|name| book.styles.styles.get(name)) {
            style = style.with(own);
        }
        // What every cell has anyway, which a file does not say.
        style.vertical = style.vertical.filter(|at| *at != Vertical::Bottom);
        style.color = style.color.filter(|color| *color != Color::token("text"));
        style.size = style.size.filter(|size| *size != self.kit.font.size);
        fields(&style)
    }
}

/// The fields that a style sets.
pub fn fields(style: &CellStyle) -> Map<String, Value> {
    match serde_json::to_value(style) {
        Ok(Value::Object(fields)) => fields,
        _ => Map::new(),
    }
}

/// The code that the name of a number format stands for.
pub fn code<'a>(
    name: &str,
    own: &'a BTreeMap<String, String>,
    kit: &'a SheetKit,
) -> Option<&'a str> {
    let built_in = || BUILTIN_FORMATS.iter().find(|(own, _)| *own == name).map(|(_, code)| *code);
    own.get(name).or_else(|| kit.formats.get(name)).map(String::as_str).or_else(built_in)
}

/// Whether two cells hold the same. A number is a date only by its format.
fn is_same(a: &Content, b: &Content) -> bool {
    let number = |content: &Content| match content {
        Content::Number(n) => Some(*n),
        Content::Date(date) => Some(Date::serial(*date)),
        _ => None,
    };
    if let (Content::Formula(a), Content::Formula(b)) = (a, b) {
        return formula::is_same(a, b);
    }
    match (number(a), number(b)) {
        (Some(a), Some(b)) => (a - b).abs() <= 1e-12 * a.abs().max(b.abs()),
        _ => a == b,
    }
}

/// Stands before the id of a sheet that is new, as it is in the edited file.
const NEW: &str = "new:";

/// The whole list of names as it is in the file, when any of them is new or stands for something else.
fn names(
    session: &Session,
    edited: &Book,
    pairs: &[Pair],
    notes: &mut Vec<String>,
) -> Vec<DefinedName> {
    let old: Vec<DefinedName> = session.book().workbook.names.clone();
    let key = |name: &DefinedName| (name.sheet.clone(), name.name.to_lowercase());
    let mut changed = Vec::new();
    let mut seen = BTreeSet::new();
    for name in &edited.workbook.names {
        let mut name = name.clone();
        if let Some(id) = &name.sheet {
            let pair = pairs.iter().find(|pair| pair.now == *id);
            name.sheet = Some(pair.map_or_else(|| format!("{NEW}{id}"), |pair| pair.was.clone()));
        }
        seen.insert(key(&name));
        let was = old.iter().find(|own| key(own) == key(&name));
        let is_same = |own: &DefinedName| {
            let read = |name: &DefinedName| format!("={}", name.refers_to.trim_start_matches('='));
            formula::is_same(&read(own), &read(&name))
        };
        if !was.is_some_and(is_same) {
            changed.push(name);
        }
    }
    let gone: Vec<String> =
        old.iter().filter(|own| !seen.contains(&key(own))).map(|own| own.name.clone()).collect();
    if !gone.is_empty() {
        notes.push(format!(
            "Names were taken away in Excel, which is not suggested: {}.",
            crate::workbook::some(&gone)
        ));
    }
    changed
}

/// The conditional formats of a sheet with their looks in place of the names of those.
fn ruled(book: &Book, settings: &SheetSettings) -> BTreeSet<String> {
    let one = |own: &Item<Conditional>| {
        let mut text = serde_json::to_value(own).unwrap_or_default();
        if let Some(name) = text.get("style").and_then(Value::as_str) {
            text["style"] = serde_json::to_value(book.styles.styles.get(name)).unwrap_or_default();
        }
        text.to_string()
    };
    settings.conditional.iter().map(one).collect()
}

/// Tells of the rest that changed, which is for a person to do again.
fn others(session: &Session, edited: &Book, pairs: &[Pair], notes: &mut Vec<String>) {
    let old = session.book();
    let mut rules = Vec::new();
    let mut layout = Vec::new();
    let empty = SheetSettings::default();
    for pair in pairs {
        let a = old.sheets.get(&pair.was).map_or(&empty, |own| &own.settings);
        let b = &edited.sheets[&pair.now].settings;
        let name = quoted(old.sheet_name(&pair.was));
        if a.validation != b.validation || ruled(old, a) != ruled(edited, b) {
            rules.push(name.clone());
        }
        if a.merges != b.merges || a.freeze != b.freeze {
            layout.push(name);
        }
    }
    // What it shows and how, but not its colours and sizes, which every program writes its own way.
    let drawn = |book: &Book| -> BTreeSet<String> {
        let one = |chart: &Chart| {
            let series = chart.series.iter().map(|own| (&own.name, &own.values, &own.x));
            let series: Vec<_> = series.collect();
            format!("{:?} {:?} {:?} {series:?}", chart.kind, chart.title, chart.categories)
        };
        book.charts.values().map(one).collect()
    };
    let tables = |book: &Book| -> BTreeSet<(String, String)> {
        book.tables.values().map(|own| (own.name.clone(), own.range.clone())).collect()
    };
    let mut tell = |is: bool, text: String| notes.extend(is.then_some(text));
    tell(
        !rules.is_empty(),
        format!(
            "Conditional formats or validation changed in Excel on {}, which is not suggested.",
            crate::workbook::some(&rules)
        ),
    );
    tell(
        !layout.is_empty(),
        format!(
            "Merged cells or frozen rows changed in Excel on {}, which is not suggested.",
            crate::workbook::some(&layout)
        ),
    );
    tell(drawn(old) != drawn(edited), "Charts changed in Excel, which is not suggested.".into());
    tell(tables(old) != tables(edited), "Tables changed in Excel, which is not suggested.".into());
}

/// Whether the file has other scenarios than it had.
fn scenarios(was: &Import, now: &Import, pairs: &[Pair]) -> bool {
    let is_new = |id: &String| !pairs.iter().any(|pair| pair.now == *id);
    now.scenarios.keys().any(is_new)
        || pairs.iter().any(|pair| {
            let mut own = now.scenarios.get(&pair.now).cloned().unwrap_or_default();
            for one in &mut own {
                one.cells.retain_mut(|(at, _)| home(pair, *at).map(|to| *at = to).is_some());
            }
            own != was.scenarios.get(&pair.was).cloned().unwrap_or_default()
        })
}

/// What was written on cells since the export.
fn remarks((was, now): (&Import, &Import), edited: &Book, pairs: &[Pair], out: &mut Edits) {
    let old: Vec<(&str, CellPos, &str)> = {
        let threads = was.book.comments.values();
        let all = threads.filter_map(|thread| Some((thread.anchors.first()?, &thread.comments)));
        let all = all.flat_map(|(anchor, own)| own.iter().map(move |own| (anchor, own)));
        all.map(|(anchor, own)| (anchor.sheet.as_str(), anchor.a1.start, own.body.trim())).collect()
    };
    let open: Vec<(&str, CellPos)> = {
        let threads = was.book.comments.values().filter(|thread| thread.status == Status::Open);
        let places = threads.filter_map(|thread| thread.anchors.first());
        places.map(|anchor| (anchor.sheet.as_str(), anchor.a1.start)).collect()
    };
    for thread in edited.comments.values() {
        let Some(anchor) = thread.anchors.first() else { continue };
        let pair = pairs.iter().find(|pair| pair.now == anchor.sheet);
        let at = anchor.a1.start;
        let home = pair.and_then(|pair| Some((pair.was.as_str(), home(pair, at)?)));
        let is_old = |body: &str| {
            // Some programs put the author's name before it.
            let is_it = |own: &str| {
                body.strip_suffix(own)
                    .is_some_and(|by| by.is_empty() || by.trim_end().ends_with(':'))
            };
            old.iter().any(|(sheet, cell, own)| home == Some((*sheet, *cell)) && is_it(own))
        };
        let name = quoted(edited.sheet_name(&anchor.sheet));
        let cell = home.map_or(at, |(_, cell)| cell);
        if thread.status == Status::Resolved && open.iter().any(|open| home == Some(*open)) {
            out.notes.push(format!("The comments on {name}!{cell} were resolved in Excel."));
        }
        let mut tell = |author: &str, text: &str| {
            let (author, text) = (author.into(), text.into());
            out.remarks.push(Remark { cell: format!("{name}!{cell}"), author, text });
        };
        // A program without threads keeps the note beside one. What was written after it is all that is new.
        let note = now.cell_notes.get(&anchor.sheet).and_then(|notes| notes.get(&at));
        let before = home.and_then(|(sheet, cell)| was.cell_notes.get(sheet)?.get(&cell));
        if let (Some(note), Some(before)) = (note.filter(|note| !note.is_copy), before)
            && let Some(more) = note.text.strip_prefix(&before.text)
        {
            for (author, text) in remarks::answers(more, "") {
                tell(&author, &text);
            }
            continue;
        }
        for own in thread.comments.iter().filter(|own| !is_old(own.body.trim())) {
            tell(&own.author.name, &own.body);
        }
    }
}
