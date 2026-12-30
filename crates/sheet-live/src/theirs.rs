//! What a person did on a sheet while Claude builds it.
//!
//! The rest of the draft goes on at once, so one typed note does not turn a hundred cells into
//! suggestions. What the person typed, formatted or asked about stays as it is: a change that would
//! make it anything else is a suggestion.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map as Json, Value};
use sheet_model::cells::{CellLine, Content, SheetCells};

use crate::Draft;
use crate::wire::Axes;

#[derive(Clone, Debug, Default)]
struct Kept {
    /// What it showed before the person's first change, when they changed it.
    before: Option<CellLine>,
    content: bool,
    look: bool,
    /// Somebody asked or said something about it.
    talked_of: bool,
    /// It was there when they asked for a draft, so all of it is theirs.
    there: bool,
}

/// A field of a sheet's layout, or an entry of one of its lists.
#[derive(Clone, Debug, PartialEq)]
struct Field {
    path: Vec<String>,
    entry: Option<Value>,
}

#[derive(Debug, Default)]
struct Sheet {
    /// By the ids of row and column, so that they are found where they went.
    cells: BTreeMap<String, Kept>,
    layout: Vec<Field>,
    name: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Theirs {
    sheets: BTreeMap<String, Sheet>,
    /// The charts, tables and other files they changed, with the sheet each is on.
    parts: BTreeMap<String, String>,
}

impl Theirs {
    /// Notes what a cell showed before a change of theirs, and what it shows now.
    pub fn cell(
        &mut self,
        sheet: &str,
        key: &str,
        before: Option<&CellLine>,
        after: Option<&CellLine>,
    ) {
        let there = self.sheets.get(sheet).is_some_and(|sheet| sheet.cells.contains_key(key));
        if !there && content(before) == content(after) && look(before) == look(after) {
            return;
        }
        let cells = &mut self.sheets.entry(sheet.into()).or_default().cells;
        let kept = cells.entry(key.into()).or_default();
        let first = || before.cloned().unwrap_or_else(|| CellLine::new(Content::Blank));
        let was = Some(&*kept.before.get_or_insert_with(first));
        kept.content = content(was) != content(after);
        // What is typed gives the cell its role, which is no wish of theirs about its look.
        let role = after.and_then(|line| line.role);
        let was = was.map(|was| CellLine {
            role: if kept.content { role } else { was.role },
            ..was.clone()
        });
        kept.look = look(was.as_ref()) != look(after);
        // What they took back is nothing of theirs.
        if !kept.content && !kept.look && !kept.talked_of && !kept.there {
            cells.remove(key);
        }
    }

    pub fn talked_of(&mut self, sheet: &str, keys: impl Iterator<Item = String>) {
        let cells = &mut self.sheets.entry(sheet.into()).or_default().cells;
        for key in keys {
            cells.entry(key).or_default().talked_of = true;
        }
    }

    /// Notes the cells that are there before a draft, unless one holds nothing and looks like nothing.
    pub fn there<'a>(&mut self, sheet: &str, cells: impl Iterator<Item = (String, &'a CellLine)>) {
        let kept = &mut self.sheets.entry(sheet.into()).or_default().cells;
        for (key, line) in cells {
            if line.content != Content::Blank || look(Some(line)) != look(None) {
                kept.entry(key).or_default().there = true;
            }
        }
    }

    pub fn layout(&mut self, sheet: &str, before: &Value, after: &Value) {
        let fields = &mut self.sheets.entry(sheet.into()).or_default().layout;
        differences(before, after, &mut Vec::new(), fields);
    }

    pub fn name(&mut self, sheet: &str) {
        self.sheets.entry(sheet.into()).or_default().name = true;
    }

    pub fn part(&mut self, path: &str, on: &str) {
        self.parts.insert(path.into(), on.into());
    }

    pub fn has_part(&self, path: &str) -> bool {
        self.parts.contains_key(path)
    }

    pub fn has_sheet(&self, sheet: &str) -> bool {
        self.sheets.contains_key(sheet) || self.parts.values().any(|on| on == sheet)
    }

    /// Forgets what they did on a sheet.
    pub fn forget(&mut self, sheet: &str) {
        self.sheets.remove(sheet);
    }

    /// Keeps only the sheets that are still being built. Every change to another is a suggestion.
    pub fn retain(&mut self, is_building: impl Fn(&str) -> bool) {
        self.sheets.retain(|id, _| is_building(id));
        self.parts.retain(|_, on| is_building(on));
    }

    /// Whether a draft leaves all of it as it is.
    pub fn stay_in(&self, draft: &Draft) -> bool {
        let files = draft.session().files();
        self.sheets.iter().all(|(id, theirs)| {
            let cells = match (draft.sheets.get(id), files.sheets.get(id)) {
                (Some(Some(new)), Some(old)) => {
                    (!theirs.name || new.name == old.name) && theirs.cells_stay(old, new)
                }
                // The sheet would go, and what they did on it.
                (Some(None), Some(_)) => false,
                _ => true,
            };
            let path = format!("sheets/{id}.json");
            let layout = draft.parts.get(&path).is_none_or(|new| {
                let old = files.parts.get(&path).unwrap_or(&Value::Null);
                let new = new.as_ref().unwrap_or(&Value::Null);
                theirs.layout.iter().all(|field| field.is_same(old, new))
            });
            cells && layout
        })
    }
}

impl Sheet {
    fn cells_stay(&self, old: &SheetCells, new: &SheetCells) -> bool {
        if self.cells.is_empty() || old == new {
            return true;
        }
        let (old_axes, new_axes) = (Axes::of(old), Axes::of(new));
        let (old, new) = (old.expand(), new.expand());
        self.cells.iter().all(|(key, kept)| {
            // Its row or column can be gone since, which was no doing of this change.
            let Some(at) = old_axes.pos(key) else { return true };
            let Some(now) = new_axes.pos(key) else { return false };
            let (was, is) = (old.get(&at), new.get(&now));
            (!kept.content && !kept.talked_of && !kept.there || content(was) == content(is))
                && (!kept.look && !kept.there || look(was) == look(is))
        })
    }
}

impl Field {
    fn is_same(&self, old: &Value, new: &Value) -> bool {
        let at = |value: &Value| {
            let found = self.path.iter().try_fold(value, |value, key| value.get(key));
            found.cloned().unwrap_or_default()
        };
        let (old, new) = (at(old), at(new));
        match &self.entry {
            None => old == new,
            Some(entry) => {
                let has = |list: &Value| list.as_array().is_some_and(|list| list.contains(entry));
                has(&old) == has(&new)
            }
        }
    }
}

fn content(line: Option<&CellLine>) -> &Content {
    line.map_or(&Content::Blank, |line| &line.content)
}

/// Everything else, but for how far the cell is filled.
fn look(line: Option<&CellLine>) -> CellLine {
    let line = line.cloned().unwrap_or_else(|| CellLine::new(Content::Blank));
    CellLine { content: Content::Blank, fill: None, ..line }
}

/// Notes each field and each entry of a list that is not what it was.
fn differences(was: &Value, is: &Value, path: &mut Vec<String>, out: &mut Vec<Field>) {
    let mut note = |entry: Option<Value>| {
        let field = Field { path: path.clone(), entry };
        if !out.contains(&field) {
            out.push(field);
        }
    };
    match (was, is) {
        _ if was == is => {}
        (Value::Object(_) | Value::Null, Value::Object(_) | Value::Null) => {
            let keys = [was, is].into_iter().filter_map(Value::as_object).flat_map(Json::keys);
            for key in keys.collect::<BTreeSet<_>>() {
                let of = |value: &Value| value.get(key).cloned().unwrap_or_default();
                path.push(key.clone());
                differences(&of(was), &of(is), path, out);
                path.pop();
            }
        }
        (Value::Array(_) | Value::Null, Value::Array(_) | Value::Null) => {
            let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
            let (was, is) = (list(was), list(is));
            for entry in was.iter().filter(|entry| !is.contains(entry)) {
                note(Some(entry.clone()));
            }
            for entry in is.iter().filter(|entry| !was.contains(entry)) {
                note(Some(entry.clone()));
            }
        }
        _ => note(None),
    }
}
