//! Makes a suggestion of what was changed in an Excel file. It is made for the workbook as it was when
//! the file was exported, so that what somebody changed here since then stands against it as it does
//! against every other suggestion.

use std::collections::{BTreeMap, HashMap};

use serde_json::{Map, Value, json};
use sheet_kit::SheetKit;
use sheet_live::session::rectangles;
use sheet_live::suggest::{self, Change, Part, Pick, Stamp, Why};
use sheet_live::{Files, Refused, Session, Target};
use sheet_model::cells::{CellLine, Content, SheetCells};
use sheet_model::formula::rename_sheets;
use sheet_model::numfmt::NumberFormat;
use sheet_model::reference::quoted;
use sheet_model::{CellPos, CellRange, Role, Run, Words};
use yrs::{Transact, TransactionMut};

use crate::Import;
use crate::edits::{Edit, Edits, code, fields, opened};
use crate::workbook::some;

/// What is kept of an export, to read its edits by.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Exported {
    /// The workbook's folder.
    pub path: String,
    pub files: Files,
    /// The cells that linked data and pivots filled, by the id of their sheet. What is typed there does
    /// not stay.
    pub blocks: Vec<(String, CellRange)>,
}

impl Exported {
    pub fn new(path: impl Into<String>, session: &Session) -> Self {
        let mut files = session.files().clone();
        // Talk about the workbook changes nothing in it.
        files.parts.retain(|path, _| {
            !["comments/", "suggestions/"].iter().any(|folder| path.starts_with(folder))
        });
        let blocks = session.blocks().iter();
        let blocks = blocks.map(|block| (block.at.sheet.clone(), block.at.range));
        Self { path: path.into(), blocks: blocks.collect(), files }
    }

    pub fn to_json(&self) -> Value {
        let sheets: Map<String, Value> = self
            .files
            .sheets
            .iter()
            .map(|(id, own)| (id.clone(), own.write(None).into()))
            .collect();
        let blocks: Vec<Value> =
            self.blocks.iter().map(|(sheet, range)| json!([sheet, range.to_string()])).collect();
        json!({
            "version": 1,
            "path": self.path,
            "book": self.files.book,
            "sheets": sheets,
            "parts": self.files.parts,
            "blocks": blocks,
        })
    }

    /// Reads it back, or nothing when it is not whole.
    pub fn from_json(mut value: Value) -> Option<Self> {
        if value["version"] != 1 {
            return None;
        }
        let mut files = Files::default();
        for (id, text) in value["sheets"].as_object()? {
            files.sheets.insert(id.clone(), SheetCells::read(text.as_str()?).0);
        }
        let mut blocks = Vec::new();
        for block in value["blocks"].as_array()? {
            blocks.push((block[0].as_str()?.to_string(), block[1].as_str()?.parse().ok()?));
        }
        let path = value["path"].as_str()?.to_string();
        let (Value::Object(book), Value::Object(parts)) =
            (value["book"].take(), value["parts"].take())
        else {
            return None;
        };
        files.book = book;
        files.parts = parts.into_iter().collect();
        Some(Self { path, files, blocks })
    }
}

/// A suggestion as its file holds it.
#[derive(Clone, Debug)]
pub struct Suggestion {
    pub id: String,
    pub file: String,
    pub json: Map<String, Value>,
}

/// Makes the suggestion, or nothing when no edit is left to suggest. What is left out goes to `notes`.
/// `was` is the file as it was exported, and `live` the workbook as it is now.
pub fn suggest(
    (exported, was): (&Exported, &Import),
    edits: &Edits,
    live: &Session,
    (why, stamp): (&Why, &Stamp),
    notes: &mut Vec<String>,
) -> Result<Option<Suggestion>, Refused> {
    let kit: &SheetKit = live.kit();
    let mut files = exported.files.clone();
    know_styles(&mut files, live.files());
    let (doc, mut session) = opened(&files, kit);
    // The file has the sheets in the order of the workbook, and by a name that Excel takes.
    let order: Vec<String> = session.order().to_vec();
    let own: HashMap<String, (String, String)> = was
        .book
        .workbook
        .sheets
        .iter()
        .zip(&order)
        .map(|(entry, id)| {
            let name = session.sheet_name(id).to_string();
            (was.book.sheet_name(&entry.id).to_lowercase(), (id.clone(), name))
        })
        .collect();
    let here = |formula: &str| {
        rename_sheets(formula, &[], |sheet| {
            let known = own.get(&sheet.to_lowercase());
            Some(known.map_or(sheet, |(_, name)| name.as_str()).to_string())
        })
    };
    let content = |content: &Content| match content {
        Content::Formula(formula) => Content::Formula(here(formula)),
        other => other.clone(),
    };

    let (mut typed_over, mut there, mut kept) = (Vec::new(), Vec::new(), Vec::new());
    let mut change = |draft: &mut sheet_live::Draft| -> Result<(), Refused> {
        for (name, cells) in &edits.cells {
            let Some((id, name)) = own.get(&name.to_lowercase()) else { continue };
            let blocks: Vec<CellRange> = {
                let on = exported.blocks.iter().filter(|(sheet, _)| sheet == id);
                on.map(|(_, range)| *range).collect()
            };
            for (at, edit) in cells {
                if blocks.iter().any(|range| range.contains(*at)) {
                    if edit.content.is_some() {
                        typed_over.push(format!("{}!{at}", quoted(name)));
                    }
                    continue;
                }
                let old = draft.sheet(id).and_then(|sheet| sheet.at(*at));
                let edit = Edit { content: edit.content.as_ref().map(content), ..edit.clone() };
                let (line, is_whole) = edited(draft, old.clone(), &edit, kit)?;
                if !is_whole {
                    kept.push(format!("{}!{at}", quoted(name)));
                }
                if line != old {
                    draft
                        .sheet(id)
                        .ok_or_else(|| Refused("A sheet is gone.".into()))?
                        .put(*at, line);
                }
            }
        }
        let mut fresh: HashMap<String, String> = HashMap::new();
        for new in &edits.sheets {
            if live.order().iter().any(|id| live.sheet_name(id).eq_ignore_ascii_case(&new.name)) {
                there.push(new.name.clone());
                continue;
            }
            let mut cells = new.cells.clone();
            let mut formats: BTreeMap<String, Option<String>> = BTreeMap::new();
            let mut styles: BTreeMap<String, Option<String>> = BTreeMap::new();
            for line in cells.cells.values_mut() {
                line.content = content(&line.content);
                if let Some(name) = &line.format {
                    if !formats.contains_key(name) {
                        let code = code(name, &edits.styles.formats, kit);
                        let now = code.map(|code| draft.format_named(code)).transpose()?;
                        formats.insert(name.clone(), now);
                    }
                    line.format = formats[name].clone();
                }
                if let Some(name) = &line.style {
                    if !styles.contains_key(name) {
                        let own = edits.styles.styles.get(name).map(fields).unwrap_or_default();
                        styles.insert(name.clone(), draft.style_with(None, &own)?);
                    }
                    line.style = styles[name].clone();
                }
            }
            let is_taken = |id: &str| live.files().sheets.contains_key(id);
            let id = draft.add_sheet_beside(&new.name, is_taken)?;
            fresh.insert(new.name.to_lowercase(), id.clone());
            draft.set_sheet(&id, cells);
        }
        if !edits.names.is_empty() {
            let mut list = draft.book.get("names").and_then(Value::as_array).cloned();
            let list = list.get_or_insert_default();
            for name in &edits.names {
                let mut name = name.clone();
                name.refers_to = here(&name.refers_to);
                if let Some(sheet) = &name.sheet {
                    let sheet = sheet.to_lowercase();
                    let id = own.get(&sheet).map(|(id, _)| id).or_else(|| fresh.get(&sheet));
                    // The workbook has a sheet by this name already, and so the name stays out too.
                    let Some(id) = id else { continue };
                    name.sheet = Some(id.clone());
                }
                let mut new =
                    serde_json::to_value(&name).map_err(|why| Refused(why.to_string()))?;
                let is_it = |own: &&mut Value| {
                    let own_name = own["name"].as_str().unwrap_or_default().to_lowercase();
                    own_name == name.name.to_lowercase()
                        && own.get("sheet").and_then(Value::as_str) == name.sheet.as_deref()
                };
                let own = list.iter_mut().find(is_it);
                if let Some(own) = &own {
                    // The file has no place for the rest of what is said of a name.
                    let refers = new["ref"].take();
                    new = (*own).clone();
                    new["ref"] = refers;
                }
                let named = live.files().book.get("names").and_then(Value::as_array);
                if named.is_some_and(|all| all.contains(&new)) {
                    continue;
                }
                match own {
                    Some(own) => *own = new,
                    None => list.push(new),
                }
            }
            draft.book.insert("names".into(), Value::Array(std::mem::take(list)));
        }
        Ok(())
    };
    let version = session.version();
    let mut txn = doc.transact_mut();
    let (_, made) =
        session.propose(&mut txn, &version, (why, stamp), |_| Ok(Vec::new()), &mut change)?;
    if !there.is_empty() {
        notes.push(format!(
            "The workbook has a sheet by this name already, so the new one in the file is not suggested: \
             {}.",
            some(&there)
        ));
    }
    if !kept.is_empty() {
        notes.push(format!(
            "A color, a border or an alignment that comes with a cell's role was taken away in Excel. It \
             stays, unless the cell gets another role: {}.",
            some(&kept)
        ));
    }
    if !typed_over.is_empty() {
        notes.push(format!(
            "Linked data and pivots fill their cells from their source, so what was typed there is not \
             suggested: {}.",
            some(&typed_over)
        ));
    }
    Ok(made.id.and_then(|id| {
        let file = suggest::file(&id);
        let json = session.files().parts.get(&file)?.as_object()?.clone();
        Some(Suggestion { id, file, json })
    }))
}

/// Adds the formats and styles that came into the workbook since, so that no new one gets the name of
/// one of them.
fn know_styles(files: &mut Files, live: &Files) {
    let Some(now) = live.parts.get("styles.json") else { return };
    let own = files.parts.entry("styles.json".into()).or_insert_with(|| json!({ "version": 1 }));
    for list in ["formats", "styles"] {
        let Some(now) = now.get(list).and_then(Value::as_object) else { continue };
        let Some(own) = own.as_object_mut() else { return };
        let own = own.entry(list).or_insert_with(|| json!({}));
        let Some(own) = own.as_object_mut() else { continue };
        for (name, value) in now {
            own.entry(name).or_insert_with(|| value.clone());
        }
    }
}

/// Gives words back where they lead. Excel has one link for a cell, so an export of a cell whose words
/// lead to several places holds none of them, and neither does one of a cell that leads somewhere itself.
fn relink(has_link: bool, had: &Words, now: &mut Words) {
    if !has_link && had.links().len() < 2 {
        return;
    }
    let mut runs = now.to_runs();
    let mut from = 0;
    for (text, mark) in had.runs().filter(|(_, mark)| mark.link.is_some()) {
        let Some(at) = word_at(now, text, from) else { continue };
        from = at + text.len();
        let mut start = 0;
        runs = std::mem::take(&mut runs)
            .into_iter()
            .flat_map(|run| {
                // The part of this run before the words, the one in them, and the one after.
                let cut = |to: usize| to.clamp(start, start + run.text.len()) - start;
                let (a, b) = (cut(at), cut(from));
                start += run.text.len();
                let piece = |text: &str| Run { text: text.to_string(), mark: run.mark.clone() };
                let mut linked = piece(&run.text[a..b]);
                if linked.mark.link.is_none() {
                    // The line under them and their color stood for the link.
                    linked.mark.link.clone_from(&mark.link);
                    linked.mark.underline &= mark.underline;
                    linked.mark.color.clone_from(&mark.color);
                }
                [piece(&run.text[..a]), linked, piece(&run.text[b..])]
            })
            .filter(|run| !run.text.is_empty())
            .collect();
    }
    *now = Words::from_runs(runs);
}

/// Where these words are in a text from a place on, and are no part of a longer word.
fn word_at(text: &str, words: &str, from: usize) -> Option<usize> {
    let joins = |a: Option<char>, b: Option<char>| {
        a.zip(b).is_some_and(|(a, b)| a.is_alphanumeric() && b.is_alphanumeric())
    };
    let found = text.get(from..)?.match_indices(words).map(|(at, _)| from + at);
    found.into_iter().find(|at| {
        let after = &text[at + words.len()..];
        !joins(text[..*at].chars().next_back(), words.chars().next())
            && !joins(words.chars().next_back(), after.chars().next())
    })
}

/// The line of a cell after its edit, and whether that is all of the edit.
fn edited(
    draft: &mut sheet_live::Draft,
    old: Option<CellLine>,
    edit: &Edit,
    kit: &SheetKit,
) -> Result<(Option<CellLine>, bool), Refused> {
    if edit.is_gone {
        return Ok((None, true));
    }
    let mut is_whole = true;
    let is_new = old.is_none();
    let mut line = old.unwrap_or_else(|| CellLine::new(Content::Blank));
    line.fill = None;
    if let Some(content) = &edit.content {
        line.role = match (content, line.role) {
            (Content::Formula(_), Some(Role::Input)) => Some(Role::Calc),
            (Content::Formula(_), None) if is_new => Some(Role::Calc),
            (Content::Number(_) | Content::Date(_) | Content::Bool(_), Some(Role::Calc)) => {
                Some(Role::Input)
            }
            (Content::Number(_) | Content::Date(_) | Content::Bool(_), None) if is_new => {
                Some(Role::Input)
            }
            (_, role) => role,
        };
        let had = std::mem::replace(&mut line.content, content.clone());
        if let (Content::Text(had), Content::Text(words)) = (&had, &mut line.content) {
            relink(line.link.is_some(), had, words);
        }
    }
    if let Some(code) = &edit.format {
        // Without a date's format it is the number that Excel keeps for it.
        if let Content::Date(date) = line.content
            && !NumberFormat::parse(code).is_ok_and(|format| format.is_date())
        {
            line.content = Content::Number(date.serial());
        }
        line.format = match code.as_str() {
            "General" => None,
            code => Some(draft.format_named(code)?),
        };
    }
    if !edit.look.is_empty() {
        // What the role gives anyway needs no style.
        let given = line.role.map(|role| fields(kit.role(role))).unwrap_or_default();
        let mut look = edit.look.clone();
        for (field, value) in &mut look {
            let Some(given) = given.get(field) else { continue };
            if value == given {
                *value = Value::Null;
            } else if value.is_null() && given.is_boolean() {
                *value = false.into();
            } else if value.is_null() && field == "size" {
                *value = kit.font.size.into();
            } else if value.is_null() && field == "indent" {
                *value = 0.into();
            } else if value.is_null()
                || value
                    .as_object()
                    .into_iter()
                    .flatten()
                    .any(|(side, line)| line.is_null() && given.get(side).is_some())
            {
                is_whole = false;
            }
        }
        line.style = draft.style_with(line.style.as_deref(), &look)?;
    }
    let is_empty = line.content == Content::Blank
        && line.role.is_none()
        && line.format.is_none()
        && line.style.is_none()
        && line.link.is_none();
    Ok(((!is_empty).then_some(line), is_whole))
}

/// Puts the suggestion into the workbook, without the edits that the workbook has already, as after they
/// were taken once and the file came back again. False when none is left.
pub fn put_in(
    live: &mut Session,
    txn: &mut TransactionMut,
    made: &Suggestion,
) -> Result<bool, Refused> {
    let version = live.version();
    live.edit(
        txn,
        &version,
        |_| Ok(Vec::new()),
        |draft| {
            draft.part(&made.file).clone_from(&made.json);
            Ok(())
        },
    )?;
    let mut picks = Vec::new();
    for fit in live.suggestions().iter().filter(|open| open.id == made.id).flat_map(|o| &o.changes)
    {
        let Change::Cells { sheet, ranges, after, .. } = &fit.change else { continue };
        let Some(now) = live.files().sheets.get(sheet) else { continue };
        let plain = |cells: &SheetCells, at: CellPos| {
            cells.at(at).map(|line| CellLine { fill: None, ..line })
        };
        let cells = ranges.iter().flat_map(|range| range.cells());
        let there: Vec<CellPos> = cells.filter(|at| plain(now, *at) == plain(after, *at)).collect();
        picks.extend(rectangles(&there).into_iter().map(|range| Pick {
            id: made.id.clone(),
            part: Part::Range(Target { sheet: sheet.clone(), range }),
        }));
    }
    if !picks.is_empty() {
        live.settle(txn, &picks, false)?;
    }
    Ok(live.suggestions().iter().any(|open| open.id == made.id))
}
