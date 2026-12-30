//! Direct edits, written back into the source.
//!
//! The syntax tree says where a change goes. Only those characters are replaced, so comments,
//! formatting and the rest of the code stay as they were. Each step also works out what the tree
//! should hold afterwards, reads the new source again and compares: an edit that would land
//! anywhere else, or lose anything, is refused.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::ops::Range;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use swc_common::Spanned;
use swc_ecma_ast::{Expr, ImportSpecifier, ModuleDecl, ModuleItem, Stmt};

use crate::compile::{ImportedName, imports};
use crate::data::{Day, Kind, Listed, Row, Rows, Source, Written, dates_hold, day_of, has_date};
use crate::diagnostic::Diagnostics;
use crate::parse::{parse, split_bom, with_stack};
use crate::read::names_used;
use crate::tree::{
    Attr, ID_ATTR, ItemName, Object, Props, Setting, Tree, Unit, UnitKind, declared_names, number,
    shown_text, type_names,
};

/// One direct edit. As JSON: `{ "op": "setText", "id": "…", "text": "…" }`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum Edit {
    /// Replace the words in an element. `run` picks one of [`crate::Element::texts`] when the
    /// element holds more than text.
    SetText {
        id: String,
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        run: Option<usize>,
    },
    /// Give some of the words in an element a style of their own, in a `span` around them. `words` is
    /// the whole text in three parts: what is before them, they themselves, and what is after them.
    StyleText {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        run: Option<usize>,
        words: [String; 3],
        style: Map<String, Value>,
    },
    /// Write one of [`crate::Element::lines`] anew: its words in order, each with the elements that they
    /// stand in. `skip` leaves that many of its parts alone at the start and at the end.
    SetWords {
        id: String,
        #[serde(default)]
        line: usize,
        #[serde(default)]
        skip: [usize; 2],
        words: Vec<SomeWords>,
    },
    /// Merge into the inline style. A null takes the property away.
    SetStyle {
        id: String,
        style: Map<String, Value>,
    },
    /// Set a prop to plain data. A null takes the prop away.
    SetProp {
        id: String,
        name: String,
        value: Value,
    },
    /// Set a prop to a name of an import, such as `color.accent` of a kit, so that it follows what
    /// the module says.
    SetName {
        id: String,
        name: String,
        /// The imported name and its members, joined by dots.
        to: String,
    },
    /// Change data where it is written: what a prop takes, or what the piece of code `part` among the
    /// children shows, as [`crate::Element::data`] lists it. `copy` is the round of the loop. Only what
    /// differs is written anew. A date is `{ "$date": "2030-05-14" }`. A prop that is not there yet is
    /// added, and a null takes one away that holds its data itself. `sample` names the set of sample data that
    /// is shown, for data that comes from there.
    SetData {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prop: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        part: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        copy: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sample: Option<String>,
        value: Value,
    },
    /// Move an element to `index` among the elements directly inside `parent`, counted without the
    /// one that moves. It lands right after the element before it, and as the last of them also after what
    /// code draws there, such as a list. With no `parent` it stays in the one it has.
    Move {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent: Option<String>,
        index: usize,
    },
    /// Copy an element right after itself, with `style` merged into the copy.
    Duplicate {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        style: Option<Map<String, Value>>,
    },
    Remove {
        id: String,
    },
    /// Draw some of what loops draw once more: a copy of each one's item goes in its list, right after it.
    /// Several that are for the same item count once. With a `source` the items come from there, which is
    /// this file as it was before, and all go after the first of `of`. `sample` names the set of sample data
    /// that is shown. See [`crate::Element::items`].
    CopyItems {
        of: Vec<Copy>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source: Option<String>,
        /// Which items of the `source`. In an empty list they are all there is, and `of` names its copy 0.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        from: Vec<Copy>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sample: Option<String>,
    },
    /// Take items out of the lists that loops go through.
    RemoveItems {
        of: Vec<Copy>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sample: Option<String>,
    },
    /// Add an element like the one with this `id` beside it: with all that is written on it but its id, how
    /// wide it is in a table and what is in it. `index` is counted as in a move. It says `text`, with
    /// `field` as a new field of each item that the loop around has. With `cells` it holds one like each
    /// element in the other, and those are as wide as they were.
    InsertLike {
        id: String,
        index: usize,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        text: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        field: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        cells: bool,
    },
    /// Copy an element in what a loop draws right after itself. What the one piece of code in it shows of
    /// each item goes in a new field, so that the copy has words of its own.
    CopyField {
        id: String,
    },
    /// Wrap siblings in one `div`, placed where the first of them is. In a drawing the `tag` is `g`, and
    /// it is placed where the last of them is, so that nothing of it goes behind what it lay over. With a
    /// `name` that becomes its id.
    Group {
        ids: Vec<String>,
        #[serde(default)]
        style: Map<String, Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tag: Option<GroupTag>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    /// Put an element's children in its place.
    Ungroup {
        id: String,
    },
    /// Add one new element, written as JSX, counted as in a move.
    Insert {
        parent: String,
        index: usize,
        jsx: String,
    },
    /// Write an id into the source, so that it outlives any later change around the element. Do
    /// this when a comment or a link is anchored to it. With no `as`, a short id is made.
    Pin {
        id: String,
        #[serde(default, rename = "as", skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    /// Give the file a name from a module: `name` of what the module exports, or its default export,
    /// called `local` here. Nothing changes when the file has it already.
    Import {
        from: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        local: String,
    },
    /// Give the file functions and values of its own, written as code, above its default export. None of
    /// their names may be used already.
    Declare {
        code: String,
    },
    /// Declare a control in `export const tweaks`, and give the default export a prop of that name
    /// with the control's `value` as its default. A control that is there already is replaced.
    AddTweak {
        name: String,
        tweak: Map<String, Value>,
    },
    /// Give one style property or one prop of an element the value of a tweak. With a `unit`, a
    /// number is written with it, such as `%`.
    UseTweak {
        id: String,
        tweak: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        style: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prop: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unit: Option<String>,
    },
}

/// One of the copies of an element that a loop draws: `copy` is the round.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Copy {
    pub id: String,
    #[serde(default)]
    pub copy: usize,
    /// The set of sample data that showed when it was copied, if that is another one than now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample: Option<String>,
}

/// Words that look alike.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SomeWords {
    pub text: String,
    /// The elements around them, from the outside in. Words next to each other that have the same one
    /// share it.
    #[serde(default, rename = "in", skip_serializing_if = "Vec::is_empty")]
    pub around: Vec<Around>,
}

/// An element around words: the one that has this `id` now, or a new one.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Around {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Its tag, `span` for a new one that names none. One that is there gets another tag with it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Plain props of a new one.
    #[serde(skip_serializing_if = "Map::is_empty")]
    pub props: Map<String, Value>,
    /// Merged into its style. A null takes the property away.
    #[serde(skip_serializing_if = "Map::is_empty")]
    pub style: Map<String, Value>,
}

/// The source after a list of edits.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Edited {
    pub source: String,
    /// Every element that is still there: its id before, and its id now.
    pub ids: BTreeMap<String, String>,
    /// For each edit, the id of the element it made, if it made one.
    pub created: Vec<Option<String>>,
}

/// An edit that was not made, and why. Nothing in its list was applied.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Refusal {
    /// Which edit of the list.
    pub edit: usize,
    pub id: Option<String>,
    pub reason: Reason,
    /// A sentence for the person or for Claude.
    pub message: String,
    /// True when the change makes sense but needs someone to change the code, so it can become a
    /// suggestion for Claude. False when the request itself was wrong.
    pub suggest: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Reason {
    /// No element has the id.
    NotFound,
    /// The edit asks for something that cannot be.
    Invalid,
    /// The value is worked out by code, which the edit would throw away.
    FromCode,
    /// A spread (`{...props}`) decides the value, or may.
    Spread,
    /// The element is not a plain child of another one.
    Placement,
    /// The code around the new place cannot see the names the element may use.
    Scope,
    /// The result did not read back as what was asked.
    Unproven,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EditError {
    /// The source does not parse, so there is nothing to edit until that is fixed.
    Broken(Diagnostics),
    Refused(Refusal),
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Broken(diagnostics) => diagnostics.fmt(f),
            Self::Refused(refusal) => refusal.fmt(f),
        }
    }
}

impl std::error::Error for Refusal {}
impl std::error::Error for EditError {}

/// Apply `edits` in order, all of them or none. Every id is one the source has now, also when an
/// earlier edit in the list changes it.
pub fn apply_edits(file: &str, source: &str, edits: &[Edit]) -> Result<Edited, EditError> {
    let edited = with_stack(file, source, || {
        let (bom, text) = split_bom(source);
        let parsed = parse(file, text)?;
        let tree = Tree::new(file, text, &parsed);
        let ids = tree.nodes.iter().map(|n| (n.id.clone(), Some(n.id.clone()))).collect();
        let doc = Doc { text: text.to_string(), tree };
        let mut session = Session { file, doc, ids, created: vec![] };
        for (index, edit) in edits.iter().enumerate() {
            session.created.push(None);
            if let Err(No { reason, message }) = session.apply(edit) {
                let suggest = !matches!(reason, Reason::NotFound | Reason::Invalid);
                let id = edit.target().map(str::to_string);
                return Ok(Err(Refusal { edit: index, id, reason, message, suggest }));
            }
        }
        Ok(Ok(Edited {
            source: format!("{bom}{}", session.doc.text),
            ids: session.ids.into_iter().filter_map(|(old, new)| Some((old, new?))).collect(),
            created: session.created,
        }))
    });
    edited.map_err(EditError::Broken)?.map_err(EditError::Refused)
}

/// What a group is written as.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GroupTag {
    #[default]
    Div,
    G,
}

impl Edit {
    fn target(&self) -> Option<&str> {
        match self {
            Self::SetText { id, .. }
            | Self::StyleText { id, .. }
            | Self::SetWords { id, .. }
            | Self::SetStyle { id, .. }
            | Self::SetProp { id, .. }
            | Self::SetName { id, .. }
            | Self::SetData { id, .. }
            | Self::Move { id, .. }
            | Self::Duplicate { id, .. }
            | Self::Remove { id }
            | Self::CopyField { id }
            | Self::Ungroup { id }
            | Self::Pin { id, .. }
            | Self::UseTweak { id, .. }
            | Self::InsertLike { id, .. }
            | Self::Insert { parent: id, .. } => Some(id),
            Self::CopyItems { of, .. } | Self::RemoveItems { of, .. } => {
                of.first().map(|one| one.id.as_str())
            }
            Self::Group { ids, .. } => ids.first().map(String::as_str),
            Self::AddTweak { .. } | Self::Import { .. } | Self::Declare { .. } => None,
        }
    }
}

#[derive(Debug)]
struct No {
    reason: Reason,
    message: String,
}

fn no<T>(reason: Reason, message: impl Into<String>) -> Result<T, No> {
    Err(No { reason, message: message.into() })
}

struct Session<'a> {
    file: &'a str,
    doc: Doc,
    /// The id each element had at the start, with the one it has now. None once it is gone.
    ids: BTreeMap<String, Option<String>>,
    created: Vec<Option<String>>,
}

impl Session<'_> {
    fn find(&self, id: &str) -> Result<usize, No> {
        match self.ids.get(id) {
            Some(Some(now)) => Ok(self.doc.tree.find(now).expect("ids follow the tree")),
            Some(None) => no(
                Reason::NotFound,
                format!("An earlier edit in the same list took away the element \"{id}\"."),
            ),
            None => no(
                Reason::NotFound,
                format!("No element has the id \"{id}\". The file may have changed since."),
            ),
        }
    }

    /// The rounds of loops that some copies are, with the element of each.
    fn rows(&self, of: &[Copy], sample: Option<&str>) -> Result<Vec<(usize, &Row)>, No> {
        if of.is_empty() {
            return no(Reason::Invalid, "Name at least one copy.");
        }
        let row = |one: &Copy| {
            let node = self.find(&one.id)?;
            Ok((node, self.doc.row(node, one.copy, sample)?))
        };
        of.iter().map(row).collect()
    }

    fn apply(&mut self, edit: &Edit) -> Result<(), No> {
        match edit {
            Edit::SetText { id, text, run } => {
                let step = self.doc.set_text(self.find(id)?, text, *run)?;
                self.step(step)
            }
            Edit::StyleText { id, run, words, style } => {
                let step = self.doc.style_text(self.find(id)?, *run, words, style)?;
                self.step(step)
            }
            Edit::SetWords { id, line, skip, words } => {
                let mut old = HashMap::new();
                for id in words.iter().flat_map(|w| &w.around).filter_map(|a| a.id.as_ref()) {
                    old.insert(id.as_str(), self.find(id)?);
                }
                let node = self.find(id)?;
                let (step, styled) = self.doc.set_words(node, *line, *skip, words, &old)?;
                let at = |key: usize| step.plan.nodes.iter().position(|n| n.key == key);
                let styled: Vec<_> =
                    styled.into_iter().filter_map(|(key, style)| Some((at(key)?, style))).collect();
                self.step(step)?;
                for (node, style) in styled {
                    self.set_style(node, style)?;
                }
                Ok(())
            }
            Edit::SetStyle { id, style } => {
                let node = self.find(id)?;
                self.set_style(node, style)
            }
            Edit::SetProp { id, name, value } => {
                let step = self.doc.set_prop(self.find(id)?, name, Setting::Value(tidy(value)))?;
                self.step(step)
            }
            Edit::SetName { id, name, to } => {
                let node = self.find(id)?;
                if !self.doc.is_imported(to) {
                    let message = format!("{to} has to be imported in this file first.");
                    return no(Reason::Scope, message);
                }
                let step = self.doc.set_prop(node, name, Setting::Code(to.clone()))?;
                self.step(step)
            }
            Edit::SetData { id, prop, part, copy, sample, value } => {
                let node = self.find(id)?;
                let place = (prop.as_deref(), *part, sample.as_deref());
                match self.doc.set_data(node, place, copy.unwrap_or(0), &tidy(value))? {
                    Some(step) => self.step(step),
                    None => Ok(()),
                }
            }
            Edit::Move { id, parent, index } => {
                let parent = parent.as_deref().map(|p| self.find(p)).transpose()?;
                match self.doc.move_to(self.find(id)?, parent, *index)? {
                    Some(step) => self.step(step),
                    None => Ok(()),
                }
            }
            Edit::Duplicate { id, style } => {
                let step = self.doc.duplicate(self.find(id)?)?;
                self.step(step)?;
                match (style, self.created.last().cloned().flatten()) {
                    (Some(style), Some(copy)) => {
                        let copy = self.doc.tree.find(&copy).expect("the copy was just made");
                        self.set_style(copy, style)
                    }
                    _ => Ok(()),
                }
            }
            Edit::Remove { id } => {
                let step = self.doc.remove(self.find(id)?)?;
                self.step(step)
            }
            Edit::CopyItems { of, source, from, sample } => {
                let sample = sample.as_deref();
                let step = match source {
                    None => self.doc.copy_items(&self.rows(of, sample)?)?,
                    Some(source) => {
                        let (_, text) = split_bom(source);
                        let Ok(parsed) = parse(self.file, text) else {
                            return no(Reason::Invalid, "What was copied cannot be read any more.");
                        };
                        let tree = Tree::new(self.file, text, &parsed);
                        let was = Doc { text: text.to_string(), tree };
                        match of.first() {
                            Some(Copy { id, copy: 0, .. })
                                if self.doc.is_emptied(self.find(id)?, sample) =>
                            {
                                self.doc.fill_list(self.find(id)?, &was, from, sample)?
                            }
                            _ => {
                                let of = self.rows(of, sample)?;
                                self.doc.paste_items(&of, &was, from, sample)?
                            }
                        }
                    }
                };
                self.step(step)
            }
            Edit::RemoveItems { of, sample } => {
                let step = self.doc.remove_items(&self.rows(of, sample.as_deref())?)?;
                self.step(step)
            }
            Edit::InsertLike { id, index, text, field, cells } => {
                let node = self.find(id)?;
                let parent = self.doc.parent_of(node).and_then(|_| {
                    let Some(parent) = self.doc.tree.nodes[node].parent else {
                        return no(Reason::Placement, "Nothing is around this element.");
                    };
                    Ok(self.doc.tree.nodes[parent].id.clone())
                })?;
                let mut says = write_text(text, true, true);
                if *field {
                    let (step, field) =
                        self.doc.new_field(self.find(&parent)?, |_| Some(self.doc.quoted(text)))?;
                    self.step(step)?;
                    says = format!("{{{field}}}");
                }
                let jsx = self.doc.made_like(self.find(id)?, &says, *cells);
                let step = self.doc.insert(self.find(&parent)?, *index, &jsx)?;
                self.step(step)
            }
            Edit::CopyField { id } => {
                let node = self.find(id)?;
                let (step, says) = self.doc.field_like(node)?;
                self.step(step)?;
                let step = self.doc.duplicate(self.find(id)?)?;
                self.step(step)?;
                let made = self.created.last().cloned().flatten().expect("the copy was just made");
                let copy = self.doc.tree.find(&made).expect("the copy was just made");
                let step = self.doc.say(copy, &says);
                self.step(step)
            }
            Edit::Group { ids, style, tag, name } => {
                let nodes = ids.iter().map(|id| self.find(id)).collect::<Result<_, _>>()?;
                let step =
                    self.doc.group(nodes, style, tag.unwrap_or_default(), name.as_deref())?;
                self.step(step)
            }
            Edit::Ungroup { id } => {
                let step = self.doc.ungroup(self.find(id)?)?;
                self.step(step)
            }
            Edit::Insert { parent, index, jsx } => {
                let step = self.doc.insert(self.find(parent)?, *index, jsx)?;
                self.step(step)
            }
            Edit::Pin { id, name } => match self.doc.pin(self.find(id)?, name.as_deref())? {
                Some(step) => self.step(step),
                None => Ok(()),
            },
            Edit::Import { from, name, local } => {
                match self.doc.import(from, name.as_deref().unwrap_or("default"), local)? {
                    Some(step) => self.step(step),
                    None => Ok(()),
                }
            }
            Edit::Declare { code } => {
                let step = self.doc.declare(code)?;
                self.step(step)
            }
            Edit::AddTweak { name, tweak } => {
                let step = self.doc.add_tweak(name, tweak)?;
                self.step(step)
            }
            Edit::UseTweak { id, tweak, style, prop, unit } => {
                let node = self.find(id)?;
                let value = self.doc.tweak_value(node, tweak, unit.as_deref())?;
                let step = match (style, prop) {
                    (Some(style), None) => self.doc.set_style(node, style, value)?,
                    (None, Some(prop)) => Some(self.doc.set_prop(node, prop, value)?),
                    _ => {
                        return no(Reason::Invalid, "Name one style property or one prop to set.");
                    }
                };
                step.map_or(Ok(()), |step| self.step(step))
            }
        }
    }

    /// One property at a time, so each is proven on its own. No edit here moves the element, so
    /// its place in the tree holds.
    fn set_style(&mut self, node: usize, style: &Map<String, Value>) -> Result<(), No> {
        for (name, value) in style {
            if let Some(step) = self.doc.set_style(node, name, Setting::Value(tidy(value)))? {
                self.step(step)?;
            }
        }
        Ok(())
    }

    /// Make the change, and prove it.
    fn step(&mut self, step: Step) -> Result<(), No> {
        let unproven = || {
            no(
                Reason::Unproven,
                "This edit would change more of the code than it should, so it was not made.",
            )
        };
        let Some(text) = splice(&self.doc.text, step.changes) else { return unproven() };
        let Ok(parsed) = parse(self.file, &text) else { return unproven() };
        let tree = Tree::new(self.file, &text, &parsed);
        let proven = step.plan.matches(&tree) && step.check.is_none_or(|check| check(&tree));
        if !proven {
            return unproven();
        }
        // An element that was there before keeps its old position as its key.
        let now: HashMap<usize, &str> =
            step.plan.nodes.iter().zip(&tree.nodes).map(|(p, n)| (p.key, &*n.id)).collect();
        let old: HashMap<&str, usize> =
            self.doc.tree.nodes.iter().enumerate().map(|(i, n)| (&*n.id, i)).collect();
        for id in self.ids.values_mut().chain(&mut self.created) {
            *id = id.take().and_then(|id| now.get(&old[&*id]).map(|id| id.to_string()));
        }
        if let (Some(key), Some(created)) = (step.plan.created, self.created.last_mut()) {
            *created = now.get(&key).map(|id| id.to_string());
        }
        self.doc = Doc { text, tree };
        Ok(())
    }
}

/// How often a loop draws what it does, for all sets of sample data.
fn rounds(rows: &[(Option<String>, Rows)]) -> usize {
    rows.iter().map(|(_, rows)| rows.all.len()).sum()
}

pub(crate) type Change = (Range<usize>, String);
type Check = Box<dyn Fn(&Tree) -> bool>;

struct Step {
    changes: Vec<Change>,
    plan: Plan,
    check: Option<Check>,
}

/// Replace ranges that do not overlap. None if they do.
pub(crate) fn splice(text: &str, mut changes: Vec<Change>) -> Option<String> {
    changes.sort_by_key(|(range, _)| (range.start, range.end));
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (range, new) in changes {
        out.push_str(text.get(at..range.start)?);
        out.push_str(&new);
        at = range.end;
    }
    out.push_str(text.get(at..)?);
    Some(out)
}

/// What the tree should hold after a step: every element in order, and the children of each.
struct Plan {
    nodes: Vec<PlannedNode>,
    boxes: Vec<PlannedBox>,
    /// The element the step makes.
    created: Option<usize>,
    next_key: usize,
}

#[derive(Clone)]
struct PlannedNode {
    key: usize,
    name: String,
    start: usize,
}

#[derive(Clone)]
struct PlannedBox {
    key: usize,
    start: usize,
    children: Vec<Child>,
}

#[derive(Clone, Debug, PartialEq)]
enum Child {
    Text(String),
    Element(usize),
    Code,
}

/// An element with everything inside it, out of its place.
#[derive(Clone)]
struct Block {
    nodes: Vec<PlannedNode>,
    boxes: Vec<PlannedBox>,
}

impl Plan {
    fn new(tree: &Tree) -> Self {
        let nodes = tree
            .nodes
            .iter()
            .enumerate()
            .map(|(key, n)| PlannedNode { key, name: n.name.clone(), start: n.range.start })
            .collect();
        let boxes = tree
            .containers
            .iter()
            .enumerate()
            .map(|(key, c)| PlannedBox { key, start: c.start, children: children(&c.units) })
            .collect();
        let next_key = tree.nodes.len().max(tree.containers.len());
        Self { nodes, boxes, created: None, next_key }
    }

    fn key(&mut self) -> usize {
        self.next_key += 1;
        self.next_key - 1
    }

    fn children(&mut self, container: usize) -> &mut Vec<Child> {
        &mut self.boxes.iter_mut().find(|b| b.key == container).expect("a known parent").children
    }

    fn place_of(&mut self, container: usize, node: usize) -> usize {
        let children = self.children(container);
        children.iter().position(|c| *c == Child::Element(node)).expect("a direct child")
    }

    fn copy(&self, range: &Range<usize>) -> Block {
        Block {
            nodes: self.nodes.iter().filter(|n| range.contains(&n.start)).cloned().collect(),
            boxes: self.boxes.iter().filter(|b| range.contains(&b.start)).cloned().collect(),
        }
    }

    fn take(&mut self, tree: &Tree, node: usize, container: usize) -> Block {
        let range = &tree.nodes[node].range;
        let block = self.copy(range);
        self.nodes.retain(|n| !range.contains(&n.start));
        self.boxes.retain(|b| !range.contains(&b.start));
        let place = self.place_of(container, node);
        self.children(container).remove(place);
        block
    }

    /// Give a copied block keys of its own.
    fn renew(&mut self, mut block: Block) -> Block {
        let mut keys = HashMap::new();
        for node in &mut block.nodes {
            let key = self.key();
            keys.insert(node.key, key);
            node.key = key;
        }
        for planned in &mut block.boxes {
            planned.key = self.key();
            for child in &mut planned.children {
                if let Child::Element(key) = child {
                    *key = keys[key];
                }
            }
        }
        block
    }

    /// Put a block among the children of `container`, where the text goes in at offset `at`.
    fn put(&mut self, block: Block, container: usize, place: usize, at: usize) {
        let root = block.nodes[0].key;
        self.children(container).insert(place, Child::Element(root));
        let nodes = self.nodes.iter().filter(|n| n.start < at).count();
        self.nodes.splice(nodes..nodes, block.nodes);
        let boxes = self.boxes.iter().filter(|b| b.start < at).count();
        self.boxes.splice(boxes..boxes, block.boxes);
    }

    fn matches(&self, tree: &Tree) -> bool {
        self.nodes.len() == tree.nodes.len()
            && self.boxes.len() == tree.containers.len()
            && self.nodes.iter().zip(&tree.nodes).all(|(p, n)| p.name == n.name)
            && self.boxes.iter().zip(&tree.containers).all(|(planned, container)| {
                let mut found = children(&container.units);
                for child in &mut found {
                    if let Child::Element(i) = child {
                        *i = self.nodes[*i].key;
                    }
                }
                joined(found) == joined(planned.children.clone())
            })
    }
}

fn children(units: &[Unit]) -> Vec<Child> {
    let child = |unit: &Unit| match &unit.kind {
        UnitKind::Text(t) | UnitKind::Quoted(t) => Child::Text(t.clone()),
        UnitKind::Element(i) => Child::Element(*i),
        _ => Child::Code,
    };
    units.iter().filter(|u| u.shows()).map(child).collect()
}

/// Text next to text reads as one. Spacing is left out: taking a line away changes where JSX trims,
/// and only the text edit promises exact words, which it checks for itself.
fn joined(children: Vec<Child>) -> Vec<Child> {
    let mut out: Vec<Child> = vec![];
    for child in children {
        let Child::Text(text) = child else {
            out.push(child);
            continue;
        };
        let text: String = text.split_whitespace().collect();
        match out.last_mut() {
            _ if text.is_empty() => {}
            Some(Child::Text(before)) => before.push_str(&text),
            _ => out.push(Child::Text(text)),
        }
    }
    out
}

/// Where a new child goes.
struct Target {
    container: usize,
    /// Its index among the children in the plan, before anything is taken out.
    place: Place,
}

/// A position beside something that is already there.
#[derive(Clone, Debug, PartialEq)]
enum Place {
    Before(usize),
    After(Range<usize>, Option<usize>),
    /// Into an element with nothing in it.
    Only(usize),
}

/// Elements that cannot hold anything.
const VOID: [&str; 14] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

/// The elements that get another style once the words are in, by where they are, and that style.
type Restyles<'a> = Vec<(usize, &'a Map<String, Value>)>;

/// Words with the elements around them, as they are written: see [`Doc::set_words`].
struct Wording<'a, 'w> {
    doc: &'a Doc,
    old: &'a HashMap<&'a str, usize>,
    /// The elements that stand somewhere already. Another part of their words gets a copy.
    used: HashSet<usize>,
    plan: Plan,
    code: String,
    block: Block,
    styled: Vec<(usize, &'w Map<String, Value>)>,
}

impl<'w> Wording<'_, 'w> {
    /// `edges` says whether a space at the start and at the end holds where these words go.
    fn all(
        &mut self,
        words: &[&'w SomeWords],
        depth: usize,
        edges: [bool; 2],
    ) -> Result<Vec<Child>, No> {
        let mut children = vec![];
        let mut at = 0;
        while at < words.len() {
            let around = words[at].around.get(depth);
            let same = |w: &&&SomeWords| w.around.get(depth) == around;
            let end = at + words[at..].iter().take_while(same).count();
            let some = &words[at..end];
            let here = [at > 0 || edges[0], end < words.len() || edges[1]];
            children.push(match around {
                None => {
                    let text: String = some.iter().map(|w| w.text.as_str()).collect();
                    self.code.push_str(&write_text(&text, here[0], here[1]));
                    Child::Text(text)
                }
                Some(around) => Child::Element(self.one(around, some, depth)?),
            });
            at = end;
        }
        Ok(children)
    }

    fn one(
        &mut self,
        around: &'w Around,
        words: &[&'w SomeWords],
        depth: usize,
    ) -> Result<usize, No> {
        let old = around.id.as_ref().map(|id| self.old[id.as_str()]);
        let was = old.map(|n| self.doc.tree.nodes[n].name.clone());
        let name = around.name.clone().or(was).unwrap_or_else(|| "span".into());
        let plain = name.starts_with(|c: char| c.is_ascii_lowercase())
            && name.chars().all(|c| c.is_ascii_alphanumeric());
        // One that is there stays what it is, and a new one can be a component that the file imports.
        if !plain
            && old.is_none_or(|n| self.doc.tree.nodes[n].name != name)
            && !self.doc.is_imported(&name)
        {
            return no(Reason::Invalid, format!("\"{name}\" is not a tag for words."));
        }
        let first = old.is_some_and(|n| self.used.insert(n));
        let (key, inside) = match old {
            Some(n) if first => (n, self.doc.tree.nodes[n].container),
            _ => (self.plan.key(), self.plan.key()),
        };
        let opening = match old {
            Some(n) => self.doc.opening(n, &name, !first),
            None => self.doc.new_opening(&name, around)?,
        };
        self.code.push_str(&opening);
        if old.is_some() && !around.style.is_empty() {
            self.styled.push((key, &around.style));
        }
        self.block.nodes.push(PlannedNode { key, name: name.clone(), start: 0 });
        let place = self.block.boxes.len();
        self.block.boxes.push(PlannedBox { key: inside, start: 0, children: vec![] });
        self.block.boxes[place].children = self.all(words, depth + 1, [true, true])?;
        self.code.push_str(&format!("</{name}>"));
        Ok(key)
    }
}

/// A source and its tree. Every method works out a step and changes nothing.
pub(crate) struct Doc {
    pub text: String,
    pub tree: Tree,
}

impl Doc {
    fn step(&self, changes: Vec<Change>) -> Step {
        Step { changes, plan: Plan::new(&self.tree), check: None }
    }

    // Text

    fn can_hold(&self, node: usize) -> Result<(), No> {
        let element = &self.tree.nodes[node];
        let name = &element.name;
        if VOID.contains(&&**name) {
            return no(Reason::Invalid, format!("A <{name}> cannot hold text."));
        }
        if element.attrs.iter().any(|a| {
            matches!(a, Attr::Named { name, .. }
                if name == "children" || name == "dangerouslySetInnerHTML")
        }) {
            return no(
                Reason::FromCode,
                format!("The content of this <{name}> comes from a prop."),
            );
        }
        Ok(())
    }

    /// Which of the children that show the text `run` is, or the only one there is. None in an element that
    /// holds nothing.
    fn text_at(&self, node: usize, run: Option<usize>) -> Result<Option<usize>, No> {
        self.can_hold(node)?;
        let element = &self.tree.nodes[node];
        let name = &element.name;
        let units = &self.tree.containers[element.container].units;
        let shown: Vec<&Unit> = units.iter().filter(|u| u.shows()).collect();
        let runs: Vec<usize> = (0..shown.len()).filter(|i| shown[*i].text().is_some()).collect();
        Ok(match (run, &shown[..]) {
            (Some(run), _) => match runs.get(run) {
                Some(place) => Some(*place),
                None => {
                    let message = format!(
                        "This <{name}> has {} pieces of text, so there is no piece {run}.",
                        runs.len()
                    );
                    return no(Reason::Invalid, message);
                }
            },
            (None, []) => None,
            (None, [only]) if only.text().is_some() => Some(0),
            (None, _) if runs.is_empty() => {
                let message = format!(
                    "What this <{name}> shows comes from code or from other elements, so it cannot be retyped here."
                );
                return no(Reason::FromCode, message);
            }
            (None, _) => {
                let message = format!(
                    "This <{name}> holds more than text. Say which piece of its text to change."
                );
                return no(Reason::Invalid, message);
            }
        })
    }

    fn set_text(&self, node: usize, text: &str, run: Option<usize>) -> Result<Step, No> {
        let place = self.text_at(node, run)?;
        let element = &self.tree.nodes[node];
        let units = &self.tree.containers[element.container].units;
        let shown: Vec<&Unit> = units.iter().filter(|u| u.shows()).collect();
        let runs: Vec<usize> = (0..shown.len()).filter(|i| shown[*i].text().is_some()).collect();
        let change = match place.map(|p| shown[p]) {
            None => self.fill(node, &write_text(text, true, true)),
            Some(Unit { range, kind: UnitKind::Quoted(_) }) => {
                (range.clone(), format!("{{{}}}", Value::from(text)))
            }
            Some(unit) => {
                let range = self.words_at(unit);
                let words =
                    write_text(text, range.start == unit.range.start, range.end == unit.range.end);
                (range, words)
            }
        };
        let mut step = self.step(vec![change]);
        let children = step.plan.children(element.container);
        match place {
            Some(place) => children[place] = Child::Text(text.to_string()),
            None => children.push(Child::Text(text.to_string())),
        }
        let mut expected = self.tree.texts(node);
        match place.and_then(|place| runs.iter().position(|p| *p == place)) {
            Some(run) => expected[run] = text.to_string(),
            None => expected.push(text.to_string()),
        }
        expected.retain(|t| !t.is_empty());
        step.check = Some(Box::new(move |tree| {
            tree.texts(node).into_iter().filter(|t| !t.is_empty()).eq(expected.iter().cloned())
        }));
        Ok(step)
    }

    /// Where the words of a text are. Line breaks and indentation around them are layout. Spaces on the
    /// same line are part of them.
    fn words_at(&self, unit: &Unit) -> Range<usize> {
        let raw = &self.text[unit.range.clone()];
        let blank = |c: char| matches!(c, ' ' | '\t' | '\n' | '\r');
        let before = raw.len() - raw.trim_start_matches(blank).len();
        let after = raw.trim_end_matches(blank).len();
        let start = if raw[..before].contains('\n') { before } else { 0 };
        let end = if raw[after..].contains('\n') { after } else { raw.len() };
        unit.range.start + start..unit.range.start + end
    }

    fn style_text(
        &self,
        node: usize,
        run: Option<usize>,
        [before, words, after]: &[String; 3],
        style: &Map<String, Value>,
    ) -> Result<Step, No> {
        let place = self.text_at(node, run)?;
        let container = self.tree.nodes[node].container;
        let shown = self.tree.containers[container].units.iter().filter(|u| u.shows());
        let unit = place.and_then(|place| shown.clone().nth(place));
        let Some((unit, text)) = unit.and_then(|unit| Some((unit, unit.text()?))) else {
            return no(Reason::Invalid, "There are no words here to style.");
        };
        if words.trim().is_empty() || format!("{before}{words}{after}").trim() != text.trim() {
            return no(Reason::Invalid, "These are not the words that are there now.");
        }
        // The spaces that part it from what is beside it stay outside.
        let lead = &text[..text.len() - text.trim_start().len()];
        let trail = &text[text.trim_end().len()..];
        let before = format!("{lead}{}", before.trim_start());
        let after = format!("{}{trail}", after.trim_end());

        let quoted = matches!(unit.kind, UnitKind::Quoted(_));
        let range = if quoted { unit.range.clone() } else { self.words_at(unit) };
        let style: Map<String, Value> = style
            .iter()
            .filter(|(_, value)| !value.is_null())
            .map(|(name, value)| (name.clone(), tidy(value)))
            .collect();
        let part = |text: &str, start: bool, end: bool| match text {
            "" => String::new(),
            text => write_text(text, start, end),
        };
        let starts = !quoted && range.start == unit.range.start;
        let ends = !quoted && range.end == unit.range.end;
        let code = format!(
            "{}<span style={{{}}}>{}</span>{}",
            part(&before, starts, true),
            write_js(&Value::Object(style), self.quote()),
            write_text(words, true, true),
            part(&after, true, ends),
        );

        let start = range.start;
        let mut step = self.step(vec![(range, code)]);
        let key = step.plan.key();
        let inside = step.plan.key();
        let block = Block {
            nodes: vec![PlannedNode { key, name: "span".into(), start }],
            boxes: vec![PlannedBox {
                key: inside,
                start,
                children: vec![Child::Text(words.clone())],
            }],
        };
        let place = place.expect("it was found there");
        let children = step.plan.children(container);
        children[place] = Child::Text(before.clone());
        children.insert(place + 1, Child::Text(after.clone()));
        step.plan.put(block, container, place + 1, start);
        step.plan.created = Some(key);

        let made =
            step.plan.nodes.iter().position(|n| n.key == key).expect("it was just put there");
        let mut expected: Vec<String> = Vec::new();
        for (at, unit) in shown.enumerate() {
            match unit.text() {
                Some(_) if at == place => expected.extend([before.clone(), after.clone()]),
                Some(text) => expected.push(text.to_string()),
                None => {}
            }
        }
        expected.retain(|text| !text.is_empty());
        let words = words.clone();
        step.check = Some(Box::new(move |tree| {
            tree.texts(made) == [words.clone()]
                && tree
                    .texts(node)
                    .into_iter()
                    .filter(|t| !t.is_empty())
                    .eq(expected.iter().cloned())
        }));
        Ok(step)
    }

    /// The opening tag of an element with this name. A copy cannot have the id that is written on it.
    fn opening(&self, node: usize, name: &str, copy: bool) -> String {
        let element = &self.tree.nodes[node];
        let start = element.range.start;
        let mut changes = vec![(1..1 + element.name.len(), name.to_string())];
        for attr in &element.attrs {
            if matches!(attr, Attr::Named { name, .. } if copy && name == ID_ATTR) {
                let (range, _) = self.drop_attr(attr.range());
                changes.push((range.start - start..range.end - start, String::new()));
            }
        }
        splice(&self.text[start..element.opening_end], changes).expect("they are apart")
    }

    fn new_opening(&self, name: &str, around: &Around) -> Result<String, No> {
        let mut code = format!("<{name}");
        for (name, value) in &around.props {
            let plain = |c: char| c.is_ascii_alphanumeric() || c == '-';
            if name == "style" || name == ID_ATTR || !name.chars().all(plain) || name.is_empty() {
                return no(Reason::Invalid, format!("\"{name}\" cannot be set here."));
            }
            let value = Setting::Value(tidy(value));
            code.push_str(&format!(" {}", write_attr(name, &value, self.quote())));
        }
        let style: Map<String, Value> = (around.style.iter())
            .filter(|(_, value)| !value.is_null())
            .map(|(name, value)| (name.clone(), tidy(value)))
            .collect();
        if !style.is_empty() {
            code.push_str(&format!(" style={{{}}}", write_js(&Value::Object(style), self.quote())));
        }
        Ok(code + ">")
    }

    /// `old` has the elements that `words` name. With the step come the elements whose style changes after
    /// it, by their key in the plan.
    fn set_words<'a>(
        &self,
        node: usize,
        line: usize,
        skip: [usize; 2],
        words: &'a [SomeWords],
        old: &HashMap<&str, usize>,
    ) -> Result<(Step, Restyles<'a>), No> {
        self.can_hold(node)?;
        let element = &self.tree.nodes[node];
        let container = element.container;
        let units = &self.tree.containers[container].units;
        let stretches = self.tree.stretches(container);
        let empty = !units.iter().any(Unit::shows);
        let part = match stretches.get(line) {
            Some(all) if skip[0] + skip[1] < all.len() => &all[skip[0]..all.len() - skip[1]],
            None if empty && line == 0 => &[],
            _ => return no(Reason::NotFound, "These words are not there any more."),
        };
        let inside = |n: usize| {
            part.iter().any(|u| {
                let range = &units[*u].range;
                range.contains(&self.tree.nodes[n].range.start)
            })
        };
        if !old.values().all(|n| inside(*n)) {
            return no(Reason::Invalid, "The elements around words have to be from the same line.");
        }
        let words: Vec<&SomeWords> = words.iter().filter(|w| !w.text.is_empty()).collect();

        let range = match (part.first(), part.last()) {
            (Some(first), Some(last)) => {
                let edge = |u: usize| match &units[u].kind {
                    UnitKind::Text(_) => self.words_at(&units[u]),
                    _ => units[u].range.clone(),
                };
                edge(*first).start..edge(*last).end
            }
            _ => 0..0,
        };
        let beside = |c: Option<char>| part.is_empty() || !c.is_some_and(char::is_whitespace);
        let edges = [
            beside(self.text[..range.start].chars().next_back()),
            beside(self.text[range.end..].chars().next()),
        ];
        let step = self.step(vec![]);
        let mut writing = Wording {
            doc: self,
            old,
            used: HashSet::new(),
            plan: step.plan,
            code: String::new(),
            block: Block { nodes: vec![], boxes: vec![] },
            styled: vec![],
        };
        let children = writing.all(&words, 0, edges)?;
        let Wording { mut plan, code, mut block, styled, .. } = writing;

        // Where the first of them was, and how many children there were.
        let shown = |u: &usize| units[..*u].iter().filter(|u| u.shows()).count();
        let place = part.first().map_or(0, shown);
        let start = if part.is_empty() { element.opening_end } else { range.start };
        let within = |at: usize| !part.is_empty() && range.contains(&at);
        plan.nodes.retain(|n| !within(n.start));
        plan.boxes.retain(|b| !within(b.start));
        plan.children(container).splice(place..place + part.len(), children);
        for n in &mut block.nodes {
            n.start = start;
        }
        for b in &mut block.boxes {
            b.start = start;
        }
        let before = plan.nodes.iter().filter(|n| n.start < start).count();
        plan.nodes.splice(before..before, block.nodes);
        // The box of an element that holds nothing starts where its words go.
        let own = |b: &PlannedBox| b.start < start || b.key == container;
        let before = plan.boxes.iter().filter(|b| own(b)).count();
        plan.boxes.splice(before..before, block.boxes);

        let text: String = words.iter().map(|w| w.text.as_str()).collect();
        let read = |units: &[Unit]| -> String {
            let read = |u: &Unit| match &u.kind {
                UnitKind::Text(t) | UnitKind::Quoted(t) => t.clone(),
                UnitKind::Element(e) if self.tree.in_line(*e) => self.tree.read(*e),
                UnitKind::Element(e) if self.tree.nodes[*e].name == "br" => " ".into(),
                _ => String::new(),
            };
            units.iter().map(read).collect()
        };
        let expected = match (part.first(), part.last()) {
            (Some(first), Some(last)) => {
                format!("{}{text}{}", read(&units[..*first]), read(&units[last + 1..]))
            }
            _ => text,
        };
        let change = if part.is_empty() { self.fill(node, &code) } else { (range, code) };
        let check: Check = Box::new(move |tree| tree.read(node) == expected);
        Ok((Step { changes: vec![change], plan, check: Some(check) }, styled))
    }

    /// Put `content` inside an element that holds nothing.
    fn fill(&self, node: usize, content: &str) -> Change {
        let element = &self.tree.nodes[node];
        if element.closing_start.is_some() {
            return (element.opening_end..element.opening_end, content.to_string());
        }
        let opening = &self.text[..element.opening_end];
        let slash = opening.rfind('/').unwrap_or(opening.len());
        let end = opening[..slash].trim_end().len();
        (end..element.opening_end, format!(">{content}</{}>", element.name))
    }

    // Props and style

    fn set_prop(&self, node: usize, name: &str, value: Setting) -> Result<Step, No> {
        let handler = name.strip_prefix("on").is_some_and(|n| n.starts_with(char::is_uppercase));
        let plain = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_' | '$' | ':');
        if name.is_empty() || !name.chars().all(plain) || name.starts_with(char::is_numeric) {
            return no(Reason::Invalid, format!("\"{name}\" is not a prop name."));
        }
        match name {
            "style" => return no(Reason::Invalid, "Change the style one property at a time."),
            "children" => return no(Reason::Invalid, "Change the text or the children instead."),
            ID_ATTR => return no(Reason::Invalid, "Pin the element to give it a lasting id."),
            "ref" | "dangerouslySetInnerHTML" => {
                return no(Reason::FromCode, format!("The prop {name} is set in code."));
            }
            _ if handler && value != NOTHING => {
                return no(Reason::FromCode, format!("The prop {name} needs a function."));
            }
            _ => {}
        }
        let mut step = self.step(self.attr_change(node, name, &value)?.into_iter().collect());
        let name = name.to_string();
        step.check = Some(Box::new(move |tree| {
            let found = tree.nodes[node].attrs.iter().rev().find_map(|a| match a {
                Attr::Named { name: n, value, .. } if *n == name => Some(&value.setting),
                _ => None,
            });
            match found {
                None => value == NOTHING,
                Some(found) => *found == value,
            }
        }));
        Ok(step)
    }

    /// None when it is that already.
    fn set_data(
        &self,
        node: usize,
        place: (Option<&str>, Option<usize>, Option<&str>),
        copy: usize,
        value: &Value,
    ) -> Result<Option<Step>, No> {
        if !dates_hold(value) {
            return no(Reason::Invalid, "Write a date as in { \"$date\": \"2030-05-14\" }.");
        }
        let element = &self.tree.nodes[node];
        let (prop, part, sample) = place;
        if prop.is_some() == part.is_some() {
            return no(Reason::Invalid, "Name one prop or one part to set.");
        }
        let at = |s: &&Source| {
            let shown = s.sample.is_none() || s.sample.as_deref() == sample;
            shown && s.prop.as_deref() == prop && s.part == part
        };
        let Some(source) = element.data.iter().rev().find(at) else {
            let Some(prop) = prop else {
                return no(
                    Reason::FromCode,
                    format!("What this <{}> shows there is worked out by code.", element.name),
                );
            };
            let setting = if has_date(value) {
                Setting::Code(write_js(value, self.quote()))
            } else {
                Setting::Value(value.clone())
            };
            return self.set_prop(node, prop, setting).map(Some);
        };
        let from_code = || {
            let what = prop.map_or("What it shows".to_string(), |prop| format!("The prop {prop}"));
            no(Reason::FromCode, format!("{what} is worked out by code, so it cannot be set here."))
        };
        let written = match source.written.get(if source.each { copy } else { 0 }) {
            Some(Some(written)) => written,
            Some(None) => return from_code(),
            None => {
                return no(Reason::NotFound, format!("There is no copy {copy} of this element."));
            }
        };
        if written.value() == *value {
            return Ok(None);
        }
        let mut changes = vec![];
        if let Some(prop) = prop {
            let index = self.attr_index(node, prop).expect("the data of a prop");
            self.no_spread_after(node, index, prop)?;
            let range = element.attrs[index].range();
            if value.is_null() {
                if !range.contains(&written.range.start) {
                    return from_code();
                }
                changes.push(self.drop_attr(range));
            }
        }
        if changes.is_empty() {
            self.rewrite(written, value, &mut changes);
        }
        let mut step = self.step(changes);
        let (prop, value) = (prop.map(str::to_string), value.clone());
        let sample = source.sample.clone();
        let at = move |s: &&Source, prop: &Option<String>| {
            s.prop == *prop && s.part == part && s.sample == sample
        };
        step.check = Some(Box::new(move |tree| {
            let node = &tree.nodes[node];
            if let Some(s) = node.data.iter().rev().find(|s| at(s, &prop)) {
                let now = s.written.get(if s.each { copy } else { 0 }).and_then(Option::as_ref);
                return now.is_some_and(|w| w.value() == value);
            }
            let given = |name: &String| {
                node.attrs.iter().any(|a| matches!(a, Attr::Named { name: n, .. } if n == name))
            };
            value.is_null() && !prop.as_ref().is_some_and(given)
        }));
        Ok(Some(step))
    }

    /// The changes that make written data into `value`, and leave alone what stays.
    fn rewrite(&self, written: &Written, value: &Value, changes: &mut Vec<Change>) {
        if written.value() == *value {
            return;
        }
        match (&written.kind, value) {
            (Kind::Date(_, Some(place)), value) if day_of(value).is_some() => {
                changes.extend(match place {
                    Day::Numbers(place) => write_day(value).map(|day| (place.clone(), day)),
                    Day::Text(place) => value["$date"].as_str().map(|d| (place.clone(), d.into())),
                });
            }
            (Kind::Fields(fields), Value::Object(map))
                if !fields.is_empty()
                    && day_of(value).is_none()
                    && fields.iter().all(|f| map.contains_key(&f.name)) =>
            {
                for field in fields {
                    self.rewrite(&field.value, &map[&field.name], changes);
                }
                let added: Vec<String> = map
                    .iter()
                    .filter(|(name, _)| !fields.iter().any(|f| f.name == **name))
                    .map(|(name, value)| self.entry(name, value))
                    .collect();
                if let (Some(last), false) = (fields.last(), added.is_empty()) {
                    changes.push(self.after(&last.range, &added));
                }
            }
            (Kind::List(items), Value::Array(new)) if !items.is_empty() && !new.is_empty() => {
                let same = |(a, b): &(&Written, &Value)| a.value() == **b;
                let start = items.iter().zip(new).take_while(same).count();
                let end = items[start..].iter().rev().zip(new[start..].iter().rev());
                let end = end.take_while(same).count();
                let (old_end, new_end) = (items.len() - end, new.len() - end);
                let both = (old_end - start).min(new_end - start);
                for (item, value) in items[start..start + both].iter().zip(&new[start..]) {
                    self.rewrite(item, value, changes);
                }
                let at = start + both;
                let before = at.checked_sub(1).map(|i| &items[i]);
                if at < new_end {
                    let sample = Some(before.unwrap_or(&items[0]));
                    let added: Vec<String> =
                        new[at..new_end].iter().map(|v| self.like(v, sample)).collect();
                    changes.push(match before {
                        Some(before) => self.after(&before.range, &added),
                        None => {
                            let first = items[0].range.start;
                            let gap = self.gap_before(first);
                            (first..first, added.iter().map(|a| format!("{a},{gap}")).collect())
                        }
                    });
                } else if at < old_end {
                    let gone = items[at].range.start..items[old_end - 1].range.end;
                    let gone = match (before, items.get(old_end)) {
                        (None, None) => written.range.clone(),
                        _ if let Some(lines) = self.whole_lines(&gone) => lines,
                        (_, Some(next)) => gone.start..next.range.start,
                        (Some(before), None) => before.range.end..gone.end,
                    };
                    changes.push((gone, String::new()));
                }
            }
            _ => changes.push((written.range.clone(), self.like(value, Some(written)))),
        }
    }

    /// The lines of some entries, when nothing else is on them than a comment behind the last.
    fn whole_lines(&self, entries: &Range<usize>) -> Option<Range<usize>> {
        let (start, end) = (self.line_start(entries.start), self.line_end(entries.end));
        let rest = self.text[entries.end..end].trim_start_matches(',').trim();
        let alone = self.text[start..entries.start].trim().is_empty()
            && (rest.is_empty() || rest.starts_with("//"));
        let next = self.text[end..].find('\n').map(|i| end + i + 1)?;
        (alone && start > 0).then_some(start..next)
    }

    /// Entries after one that is there, each as that one stands.
    fn after(&self, last: &Range<usize>, added: &[String]) -> Change {
        let gap = self.gap_before(last.start);
        self.append(last, &added.join(&format!(",{gap}")))
    }

    fn entry(&self, name: &str, value: &Value) -> String {
        let key = if is_identifier(name) { name.to_string() } else { self.quoted(name) };
        format!("{key}: {}", write_js(value, self.quote()))
    }

    /// Data as code, with its fields in the order that something like it has.
    fn like(&self, value: &Value, sample: Option<&Written>) -> String {
        let (Value::Object(map), Some(Written { kind: Kind::Fields(fields), .. })) =
            (value, sample)
        else {
            return write_js(value, self.quote());
        };
        if map.is_empty() || day_of(value).is_some() {
            return write_js(value, self.quote());
        }
        let known = fields.iter().filter_map(|f| map.get_key_value(&f.name));
        let others = map.iter().filter(|(name, _)| !fields.iter().any(|f| f.name == **name));
        let entries: Vec<String> =
            known.chain(others).map(|(name, value)| self.entry(name, value)).collect();
        format!("{{ {} }}", entries.join(", "))
    }

    fn attr_change(&self, node: usize, name: &str, value: &Setting) -> Result<Option<Change>, No> {
        let element = &self.tree.nodes[node];
        let written = write_attr(name, value, self.quote());
        let Some(at) = self.attr_index(node, name) else {
            if *value == NOTHING {
                return Ok(None);
            }
            return Ok(Some(self.new_attr(node, &written)));
        };
        let Attr::Named { range, value: current, .. } = &element.attrs[at] else { unreachable!() };
        if current.setting == *value {
            return Ok(None);
        }
        // `color.accent` of an import stands for a plain value, so nothing is lost with it.
        if matches!(&current.setting, Setting::Code(code) if !(code.contains('.') && self.is_imported(code)))
        {
            return no(
                Reason::FromCode,
                format!("The prop {name} is worked out by code, so it cannot be set here."),
            );
        }
        self.no_spread_after(node, at, name)?;
        if *value == NOTHING {
            return Ok(Some(self.drop_attr(range)));
        }
        Ok(Some((range.clone(), written)))
    }

    /// Whether this is a name of an import, or a member of one, and nothing else in the file has the name.
    fn is_imported(&self, code: &str) -> bool {
        let root = code.split('.').next().unwrap_or_default();
        code.split('.').all(is_identifier)
            && self.tree.bound.get(root) == Some(&1)
            && imports(&self.text, &parse("", &self.text).expect("the text was parsed before"))
                .iter()
                .any(|i| i.names.iter().any(|name| name.local == root))
    }

    fn attr_index(&self, node: usize, name: &str) -> Option<usize> {
        self.tree.nodes[node]
            .attrs
            .iter()
            .rposition(|a| matches!(a, Attr::Named { name: n, .. } if n == name))
    }

    fn no_spread_after(&self, node: usize, at: usize, name: &str) -> Result<(), No> {
        let after = &self.tree.nodes[node].attrs[at..];
        if after.iter().any(|a| matches!(a, Attr::Spread { .. })) {
            return no(
                Reason::Spread,
                format!(
                    "A spread after {name} may set it again, so changing it here may do nothing."
                ),
            );
        }
        Ok(())
    }

    /// Add an attribute after the last one, on a line of its own if that one has its own.
    fn new_attr(&self, node: usize, written: &str) -> Change {
        let element = &self.tree.nodes[node];
        let Some(last) = element.attrs.last().map(Attr::range) else {
            return (element.head_end..element.head_end, format!(" {written}"));
        };
        let gap = self.gap_before(last.start);
        // A comment at the end of the line belongs to the attribute before it.
        let line_end = self.text[..self.line_end(last.end)].trim_end().len();
        let commented = self.text[last.end..line_end].trim_start().starts_with("//");
        let at = if commented && gap != " " { line_end } else { last.end };
        (at..at, format!("{gap}{written}"))
    }

    /// The space to put before a sibling of the item at `at`.
    fn gap_before(&self, at: usize) -> String {
        let indent = &self.text[self.line_start(at)..at];
        if indent.trim().is_empty() && self.line_start(at) > 0 {
            format!("{}{indent}", self.eol())
        } else {
            " ".into()
        }
    }

    pub fn drop_attr(&self, range: &Range<usize>) -> Change {
        (self.text[..range.start].trim_end().len()..range.end, String::new())
    }

    /// None when there is nothing to take away.
    fn set_style(&self, node: usize, name: &str, value: Setting) -> Result<Option<Step>, No> {
        let custom = name.strip_prefix("--").is_some_and(|n| !n.is_empty());
        let plain = |c: char| c.is_ascii_alphanumeric() || (custom && matches!(c, '-' | '_'));
        if !name.chars().all(plain)
            || !(custom || name.starts_with(|c: char| c.is_ascii_alphabetic()))
        {
            return no(
                Reason::Invalid,
                format!(
                    "\"{name}\" is not a style property. Write it as in React, such as paddingTop."
                ),
            );
        }
        if let Setting::Value(Value::Bool(_) | Value::Array(_) | Value::Object(_)) = value {
            return no(Reason::Invalid, format!("The style {name} has to be text or a number."));
        }
        let Some(change) = self.style_change(node, name, &value)? else { return Ok(None) };
        let mut step = self.step(vec![change]);
        let name = name.to_string();
        step.check = Some(Box::new(move |tree| {
            let object = tree.nodes[node].attrs.iter().rev().find_map(|a| match a {
                Attr::Named { name, value, .. } if name == "style" => value.object.as_ref(),
                _ => None,
            });
            let entry = object
                .and_then(|o| o.entries.iter().rev().find(|e| e.name.as_ref() == Some(&name)));
            match entry {
                None => value == NOTHING,
                Some(entry) => entry.setting == value,
            }
        }));
        Ok(Some(step))
    }

    fn style_change(&self, node: usize, name: &str, value: &Setting) -> Result<Option<Change>, No> {
        let element = &self.tree.nodes[node];
        let key = if is_identifier(name) { name.to_string() } else { self.quoted(name) };
        let entry = match write_setting(value, self.quote()) {
            code if code == key && matches!(value, Setting::Code(_)) => key,
            written => format!("{key}: {written}"),
        };
        let Some(at) = self.attr_index(node, "style") else {
            if element.attrs.iter().any(|a| matches!(a, Attr::Spread { .. })) {
                return no(Reason::Spread, "The style may come from a spread on this element.");
            }
            if *value == NOTHING {
                return Ok(None);
            }
            return Ok(Some(self.new_attr(node, &format!("style={{{{ {entry} }}}}"))));
        };
        let Attr::Named { range, value: current, .. } = &element.attrs[at] else { unreachable!() };
        self.no_spread_after(node, at, "style")?;
        let Some(Object { range: object, entries }) = &current.object else {
            return no(Reason::FromCode, "The style of this element is worked out by code.");
        };
        let found = entries.iter().rposition(|e| e.name.as_deref() == Some(name));
        if entries[found.unwrap_or(0)..].iter().any(|e| e.name.is_none())
            && (found.is_some() || *value == NOTHING)
        {
            return no(
                Reason::Spread,
                format!("Another part of the style may set {name} as well."),
            );
        }
        let Some(found) = found else {
            if *value == NOTHING {
                return Ok(None);
            }
            return Ok(Some(match entries.last() {
                None => (object.clone(), format!("{{ {entry} }}")),
                Some(last) => self.append(&last.range, &entry),
            }));
        };
        let current = &entries[found];
        if current.setting == *value {
            return Ok(None);
        }
        if matches!(current.setting, Setting::Code(_)) {
            return no(
                Reason::FromCode,
                format!("The style {name} is worked out by code, so it cannot be set here."),
            );
        }
        if *value != NOTHING {
            return Ok(Some((current.value_range.clone(), write_setting(value, self.quote()))));
        }
        let (start, end) = (current.range.start, current.range.end);
        let only_comma = |from: usize, to: usize| self.text[from..to].trim() == ",";
        Ok(Some(match (entries.get(found + 1), found.checked_sub(1).map(|i| &entries[i])) {
            (None, None) => self.drop_attr(range),
            (Some(next), _) if only_comma(end, next.range.start) => {
                (start..next.range.start, String::new())
            }
            (None, Some(before)) if only_comma(before.range.end, start) => {
                (before.range.end..end, String::new())
            }
            // There are comments around it, which stay.
            _ => {
                let rest = &self.text[end..];
                let rest = rest.strip_prefix(',').unwrap_or(rest).trim_start_matches([' ', '\t']);
                (start..self.text.len() - rest.len(), String::new())
            }
        }))
    }

    /// Add an entry to an object after its last one.
    fn append(&self, last: &Range<usize>, entry: &str) -> Change {
        let end = last.end;
        let gap = self.gap_before(last.start);
        let line_end = self.text[..self.line_end(end)].trim_end().len();
        let rest = self.text[end..line_end].strip_prefix(',');
        if gap != " " && rest.is_some_and(|r| r.trim_start().starts_with("//")) {
            (line_end..line_end, format!("{gap}{entry},"))
        } else {
            (end..end, format!(",{gap}{entry}"))
        }
    }

    // Tweaks

    fn add_tweak(&self, name: &str, tweak: &Map<String, Value>) -> Result<Step, No> {
        let fits = is_identifier(name) && parse("", &format!("({{ {name} }}) => {name}")).is_ok();
        if !fits || matches!(name, "key" | "ref" | "children") {
            return no(Reason::Invalid, format!("\"{name}\" cannot be the name of a tweak."));
        }
        let value = match tweak.get("value") {
            Some(value @ (Value::String(_) | Value::Number(_) | Value::Bool(_))) => tidy(value),
            _ => {
                return no(
                    Reason::Invalid,
                    "A tweak needs a value: text, a number, true or false.",
                );
            }
        };
        let Some(component) = &self.tree.component else {
            return no(
                Reason::FromCode,
                "The default export has to be a plain function, so it can take the tweak as a prop.",
            );
        };
        let taken = match &component.props {
            Props::Whole => {
                return no(
                    Reason::FromCode,
                    "The component takes its props as a whole. Write them as { … } first.",
                );
            }
            Props::Named(_, taken) => taken.iter().find(|p| p.name.as_deref() == Some(name)),
            Props::None(_) => None,
        };
        if taken.is_some_and(|p| !p.plain || matches!(p.default, Some(Setting::Code(_)))) {
            return no(Reason::FromCode, format!("The prop {name} is worked out by code."));
        }
        let elsewhere = self.tree.bound.get(name).copied().unwrap_or(0);
        if elsewhere > usize::from(taken.is_some()) {
            return no(
                Reason::Scope,
                format!("The code already uses the name {name} for something else."),
            );
        }

        let written = format!("{name} = {}", write_js(&value, self.quote()));
        let prop = match (&component.props, taken) {
            (_, Some(prop)) => (prop.range.clone(), written),
            (Props::Named(open, props), None) => match props.last() {
                None => (*open..*open, format!(" {written} ")),
                Some(rest) if rest.name.is_none() => {
                    let gap = self.gap_before(rest.range.start);
                    (rest.range.start..rest.range.start, format!("{written},{gap}"))
                }
                Some(last) => self.append(&last.range, &written),
            },
            (Props::None(open), None) => (*open..*open, format!("{{ {written} }}")),
            (Props::Whole, None) => unreachable!("refused above"),
        };
        let tweak = tidy(&Value::Object(tweak.clone()));
        let step = self.step(vec![prop, self.tweak_change(name, &tweak)?]);
        let mut expected: Vec<_> = self.tweaks().collect();
        let new = (Some(name.to_string()), Setting::Value(tweak));
        match expected.iter().position(|(n, _)| *n == new.0) {
            Some(at) => expected[at] = new,
            None => expected.push(new),
        }
        let name = name.to_string();
        let check: Check = Box::new(move |tree| {
            let default = tree.component.as_ref().is_some_and(|c| match &c.props {
                Props::Named(_, props) => props.iter().any(|p| {
                    p.name.as_ref() == Some(&name)
                        && p.default == Some(Setting::Value(value.clone()))
                }),
                _ => false,
            });
            default && tweaks(tree).eq(expected.iter().cloned())
        });
        Ok(Step { check: Some(check), ..step })
    }

    fn tweaks(&self) -> impl Iterator<Item = (Option<String>, Setting)> {
        tweaks(&self.tree)
    }

    fn tweak_change(&self, name: &str, tweak: &Value) -> Result<Change, No> {
        let entry = format!("{name}: {}", write_js(tweak, self.quote()));
        let Some(Object { range, entries }) = &self.tree.tweaks else {
            if self.tree.bound.contains_key("tweaks") {
                return no(
                    Reason::FromCode,
                    "The tweaks have to be an exported object, written out in this file.",
                );
            }
            let (at, eol) = (self.statement_end(self.tree.after_imports), self.eol());
            let declared =
                format!("export const tweaks = {{{eol}{}{entry},{eol}}};", self.indent_step());
            return Ok(if self.tree.after_imports == 0 {
                (0..0, format!("{declared}{eol}{eol}"))
            } else {
                (at..at, format!("{eol}{eol}{declared}"))
            });
        };
        if entries.iter().any(|e| e.name.is_none()) {
            return no(Reason::Spread, "A part of the tweaks may set this one as well.");
        }
        Ok(match (entries.iter().find(|e| e.name.as_deref() == Some(name)), entries.last()) {
            (Some(entry), _) => (entry.value_range.clone(), write_js(tweak, self.quote())),
            (None, Some(last)) => self.append(&last.range, &entry),
            (None, None) => (range.clone(), format!("{{ {entry} }}")),
        })
    }

    // Imports

    /// None when the file has it already.
    fn import(&self, from: &str, name: &str, local: &str) -> Result<Option<Step>, No> {
        let fits = |name: &str| is_identifier(name) && parse("", &format!("({name}) => 0")).is_ok();
        if !fits(local) || !(name == "default" || is_identifier(name)) {
            return no(Reason::Invalid, format!("\"{local}\" cannot be the name of an import."));
        }
        if from.is_empty() || from.contains(char::is_control) {
            return no(Reason::Invalid, "Name the module to import from.");
        }
        let parsed = parse("", &self.text).expect("the text was parsed before");
        let wanted = ImportedName { name: name.into(), local: local.into() };
        let known = imports(&self.text, &parsed);
        let known =
            known.iter().any(|i| i.from.as_deref() == Some(from) && i.names.contains(&wanted));
        if known && self.tree.bound.get(local) == Some(&1) {
            return Ok(None);
        }
        if known || names_used(&parsed.module).contains(local) {
            return no(
                Reason::Scope,
                format!("The code already uses the name {local} for something else."),
            );
        }
        let named = match name == local {
            true => name.to_string(),
            false => format!("{name} as {local}"),
        };
        // Beside the other names from that module, or else after the last import.
        let beside = parsed.module.body.iter().filter_map(|item| match item {
            ModuleItem::ModuleDecl(ModuleDecl::Import(i)) if !i.type_only => Some(i),
            _ => None,
        });
        let last = beside
            .filter(|i| i.src.value.as_str() == Some(from))
            .find_map(|i| i.specifiers.last().filter(|s| matches!(s, ImportSpecifier::Named(_))));
        let change = match last.filter(|_| name != "default") {
            Some(last) => self.append(&parsed.range(last.span()), &named),
            None => {
                let what = if name == "default" { local.into() } else { format!("{{ {named} }}") };
                let line = format!("import {what} from {};", self.quoted(from));
                let (at, eol) = (self.tree.after_imports, self.eol());
                if at == 0 {
                    (0..0, format!("{line}{eol}{eol}"))
                } else {
                    let at = self.statement_end(at);
                    (at..at, format!("{eol}{line}"))
                }
            }
        };
        let mut step = self.step(vec![change]);
        let local = local.to_string();
        step.check = Some(Box::new(move |tree| tree.declared.contains(&local)));
        Ok(Some(step))
    }

    fn declare(&self, code: &str) -> Result<Step, No> {
        let code = code.trim().replace('\r', "");
        let Ok(parsed) = parse("", &code) else {
            return no(Reason::Invalid, "What is declared is not code.");
        };
        let decl = |item: &ModuleItem| matches!(item, ModuleItem::Stmt(Stmt::Decl(_)));
        let names = declared_names(&parsed.module);
        let types = type_names(&parsed.module);
        if (names.is_empty() && types.is_empty()) || !parsed.module.body.iter().all(decl) {
            return no(Reason::Invalid, "Only functions and values can be declared.");
        }
        let own = parse("", &self.text).expect("the text was parsed before");
        let used = names_used(&own.module);
        if let Some(name) = names.iter().chain(&types).find(|name| used.contains(*name)) {
            return no(
                Reason::Scope,
                format!("The code already uses the name {name} for something else."),
            );
        }
        // After all others, so that they can go by those.
        let exported = |item: &ModuleItem| {
            matches!(
                item,
                ModuleItem::ModuleDecl(
                    ModuleDecl::ExportDefaultDecl(_) | ModuleDecl::ExportDefaultExpr(_)
                )
            )
        };
        let before = own.module.body.iter().take_while(|item| !exported(item)).last();
        let (written, eol) = (code.replace('\n', self.eol()), self.eol());
        let change = match before {
            Some(item) => {
                let at = self.statement_end(own.range(item.span()).end);
                (at..at, format!("{eol}{eol}{written}"))
            }
            None => (0..0, format!("{written}{eol}{eol}")),
        };
        let at = change.0.start;
        let mut step = self.step(vec![change]);
        // A component that is declared draws elements of its own.
        let block = Plan::new(&Tree::new("", &code, &parsed)).copy(&(0..code.len()));
        let block = step.plan.renew(block);
        let node = self.tree.nodes.iter().take_while(|n| n.range.start < at).count();
        let inside = self.tree.containers.iter().take_while(|c| c.start < at).count();
        step.plan.nodes.splice(node..node, block.nodes);
        step.plan.boxes.splice(inside..inside, block.boxes);
        step.check = Some(Box::new(move |tree| names.is_subset(&tree.declared)));
        Ok(step)
    }

    /// Where the line of the statement that ends at `at` ends, with a comment that is on it.
    fn statement_end(&self, at: usize) -> usize {
        let rest = self.text[at..self.line_end(at)].trim_end();
        let ends = rest.is_empty() || rest.trim_start().starts_with("//");
        if ends { at + rest.len() } else { at }
    }

    /// The code that reads a tweak at an element.
    fn tweak_value(&self, node: usize, name: &str, unit: Option<&str>) -> Result<Setting, No> {
        let takes = self.tree.component.as_ref().filter(|c| {
            matches!(&c.props, Props::Named(_, props)
                if props.iter().any(|p| p.plain && p.name.as_deref() == Some(name)))
        });
        let Some(component) = takes else {
            return no(Reason::Invalid, format!("The component has no prop {name}. Add it first."));
        };
        let inside = component.range.contains(&self.tree.nodes[node].range.start);
        if !inside || self.tree.bound.get(name) != Some(&1) {
            return no(
                Reason::Scope,
                format!("The code around this element cannot see the tweak {name}."),
            );
        }
        match unit {
            None | Some("") => Ok(Setting::Code(name.to_string())),
            Some(unit) if unit == "%" || unit.chars().all(|c| c.is_ascii_alphabetic()) => {
                Ok(Setting::Code(format!("`${{{name}}}{unit}`")))
            }
            Some(unit) => no(Reason::Invalid, format!("\"{unit}\" is not a unit.")),
        }
    }

    /// None when the element already has that id written down.
    fn pin(&self, node: usize, name: Option<&str>) -> Result<Option<Step>, No> {
        let element = &self.tree.nodes[node];
        let id = match name {
            None if element.pinned => return Ok(None),
            Some(name) if element.pinned && element.id == name => return Ok(None),
            Some(name) => name.to_string(),
            None => self.short_id(node),
        };
        self.free(&id, Some(node))?;
        let written = format!("{ID_ATTR}=\"{id}\"");
        let change = match self.attr_index(node, ID_ATTR) {
            Some(at) => (element.attrs[at].range().clone(), written),
            None => (element.head_end..element.head_end, format!(" {written}")),
        };
        let mut step = self.step(vec![change]);
        step.check =
            Some(Box::new(move |tree| tree.nodes[node].pinned && tree.nodes[node].id == id));
        Ok(Some(step))
    }

    /// Whether an id can be written, on this element when it is not a new one.
    fn free(&self, id: &str, node: Option<usize>) -> Result<(), No> {
        let plain = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ':' | '/');
        if id.is_empty() || !id.chars().all(plain) {
            return no(Reason::Invalid, "An id can hold letters, numbers, and the marks - _ . : /");
        }
        let taken = |(i, n): (usize, &crate::tree::Node)| Some(i) != node && n.pinned && n.id == id;
        if self.tree.nodes.iter().enumerate().any(taken) {
            return no(Reason::Invalid, format!("Another element already has the id \"{id}\"."));
        }
        Ok(())
    }

    /// Readable, and free: `button-3f9a2c`.
    fn short_id(&self, node: usize) -> String {
        let element = &self.tree.nodes[node];
        let tag = element.name.rsplit(['.', ':']).next().unwrap_or_default().to_lowercase();
        let mut seed = format!("{}\n{}", element.id, &self.text[element.range.clone()]);
        loop {
            // FNV-1a, which stays the same between versions of Rust.
            let hash = seed
                .bytes()
                .fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
            let id = format!("{tag}-{:06x}", (hash ^ (hash >> 32)) & 0xffffff);
            if self.tree.find(&id).is_none() {
                return id;
            }
            seed.push('+');
        }
    }

    // Structure

    /// The parent an element sits in directly, or why it cannot be moved around.
    fn parent_of(&self, node: usize) -> Result<usize, No> {
        let name = &self.tree.nodes[node].name;
        match self.tree.nodes[node].slot {
            Some(slot) if slot.direct => Ok(slot.container),
            Some(_) => no(
                Reason::Placement,
                format!(
                    "Code decides whether or how often this <{name}> is shown, so its place has to change in the code."
                ),
            ),
            None => no(
                Reason::Placement,
                format!(
                    "This <{name}> is not inside another element, so it has to stay where it is."
                ),
            ),
        }
    }

    /// Whether code draws something after the last element that stands in a container by itself.
    fn drawn_last(&self, container: usize, moved: &[usize]) -> bool {
        let last = self.tree.containers[container].units.iter().rfind(|u| match &u.kind {
            UnitKind::Element(i) => !moved.contains(i),
            kind => *kind == UnitKind::Code,
        });
        last.is_some_and(|last| last.kind == UnitKind::Code)
    }

    fn target(&self, container: usize, index: usize, moved: &[usize]) -> Result<Target, No> {
        let owner = self.tree.nodes.iter().position(|n| n.container == container);
        if let Some(owner) = owner
            && VOID.contains(&&*self.tree.nodes[owner].name)
        {
            let name = &self.tree.nodes[owner].name;
            return no(Reason::Invalid, format!("A <{name}> cannot hold other elements."));
        }
        let units = &self.tree.containers[container].units;
        if units.iter().any(|u| u.kind == UnitKind::Render) {
            return no(Reason::FromCode, "A function draws what is inside this element.");
        }
        let stays = |u: &&Unit| !matches!(&u.kind, UnitKind::Element(i) if moved.contains(i));
        let elements: Vec<usize> = units
            .iter()
            .filter(stays)
            .filter_map(|u| match u.kind {
                UnitKind::Element(i) => Some(i),
                _ => None,
            })
            .collect();
        let place = if index > elements.len() {
            let message =
                format!("There are {} elements here, so {index} is too far.", elements.len());
            return no(Reason::Invalid, message);
        } else if index > 0 && !(index == elements.len() && self.drawn_last(container, moved)) {
            let before = elements[index - 1];
            Place::After(self.tree.nodes[before].range.clone(), Some(before))
        } else if let Some(first) = elements.first().filter(|_| index == 0) {
            Place::Before(*first)
        } else {
            // After all there is, words that follow the code included.
            match (units.iter().filter(stays).rfind(|u| u.kind != UnitKind::Nothing), owner) {
                (Some(last), _) => {
                    let raw = &self.text[last.range.clone()];
                    Place::After(last.range.start..last.range.start + raw.trim_end().len(), None)
                }
                (None, Some(owner)) => Place::Only(owner),
                (None, None) => return no(Reason::Placement, "There is nothing here to add to."),
            }
        };
        Ok(Target { container, place })
    }

    /// The change that writes an element at a target. `body` gets the indentation it goes to.
    fn write_at(&self, target: &Target, body: impl Fn(&str) -> String) -> (Change, usize) {
        let eol = self.eol();
        match &target.place {
            Place::Before(node) => {
                let at = self.tree.nodes[*node].range.start;
                let indent = self.indent(at);
                let own_line = self.text[self.line_start(at)..at].trim().is_empty();
                let gap = if own_line { format!("{eol}{indent}") } else { String::new() };
                ((at..at, format!("{}{gap}", body(indent))), at)
            }
            Place::After(range, _) => {
                let indent = self.indent(range.start);
                let at = range.end;
                let own_line = self.text[at..self.line_end(at)].trim().is_empty();
                let gap = if own_line { format!("{eol}{indent}") } else { String::new() };
                ((at..at, format!("{gap}{}", body(indent))), at)
            }
            Place::Only(node) => {
                let element = &self.tree.nodes[*node];
                let indent = self.indent(element.range.start);
                let inner = format!("{indent}{}", self.indent_step());
                let content = format!("{eol}{inner}{}{eol}{indent}", body(&inner));
                let mut change = self.fill(*node, &content);
                if let Some(closing) = element.closing_start {
                    change.0.end = closing;
                }
                (change, element.opening_end)
            }
        }
    }

    /// Write a planned block at a target, in the text and in the plan.
    fn put(&self, step: &mut Step, target: &Target, block: Block, body: impl Fn(&str) -> String) {
        let (change, at) = self.write_at(target, body);
        step.changes.push(change);
        let place = match target.place {
            Place::Before(node) => step.plan.place_of(target.container, node),
            Place::After(_, Some(node)) => step.plan.place_of(target.container, node) + 1,
            Place::After(_, None) | Place::Only(_) => step.plan.children(target.container).len(),
        };
        step.plan.put(block, target.container, place, at);
    }

    fn move_to(
        &self,
        node: usize,
        parent: Option<usize>,
        index: usize,
    ) -> Result<Option<Step>, No> {
        let from = self.parent_of(node)?;
        let range = &self.tree.nodes[node].range;
        let to = parent.map_or(from, |p| self.tree.nodes[p].container);
        if range.contains(&self.tree.containers[to].start) {
            return no(Reason::Invalid, "An element cannot move into itself.");
        }
        if self.tree.containers[from].scope != self.tree.containers[to].scope {
            return no(
                Reason::Scope,
                "The new place is in another part of the code, which may not have what this element uses.",
            );
        }
        let target = self.target(to, index, &[node])?;
        if from == to {
            let siblings = self.tree.containers[from].units.iter().filter_map(|u| match u.kind {
                UnitKind::Element(i) => Some(i),
                _ => None,
            });
            let at_end = self.tree.containers[from]
                .units
                .iter()
                .rfind(|u| matches!(u.kind, UnitKind::Element(_) | UnitKind::Code));
            let covered = at_end.is_some_and(|u| u.kind == UnitKind::Code)
                && matches!(&target.place, Place::After(_, None));
            if siblings.take_while(|i| *i != node).count() == index && !covered {
                return Ok(None);
            }
        }
        let mut step = self.step(vec![self.cut(range)]);
        let block = step.plan.take(&self.tree, node, from);
        self.put(&mut step, &target, block, |indent| self.reindented(range, indent, vec![]));
        Ok(Some(step))
    }

    fn duplicate(&self, node: usize) -> Result<Step, No> {
        let container = self.parent_of(node)?;
        let range = &self.tree.nodes[node].range;
        // The copy may not share an id or a key with the original.
        let mut dropped = vec![];
        for (i, element) in self.tree.nodes.iter().enumerate() {
            if !range.contains(&element.range.start) {
                continue;
            }
            for attr in &element.attrs {
                if let Attr::Named { name, range, .. } = attr
                    && (name == ID_ATTR || (i == node && name == "key"))
                {
                    dropped.push(self.drop_attr(range));
                }
            }
        }
        let mut step = self.step(vec![]);
        let block = step.plan.copy(range);
        let block = step.plan.renew(block);
        step.plan.created = Some(block.nodes[0].key);
        let target = Target { container, place: Place::After(range.clone(), Some(node)) };
        self.put(&mut step, &target, block, |indent| {
            self.reindented(range, indent, dropped.clone())
        });
        Ok(step)
    }

    fn remove(&self, node: usize) -> Result<Step, No> {
        let container = self.parent_of(node)?;
        let mut step = self.step(vec![self.cut(&self.tree.nodes[node].range)]);
        step.plan.take(&self.tree, node, container);
        Ok(step)
    }

    /// The round of a loop that a copy of an element is.
    fn row(&self, node: usize, copy: usize, sample: Option<&str>) -> Result<&Row, No> {
        let element = &self.tree.nodes[node];
        let shown = |(of, _): &&(Option<String>, Rows)| of.is_none() || of.as_deref() == sample;
        let Some((_, rows)) = element.rows.iter().find(shown) else {
            // Says why.
            self.parent_of(node)?;
            return no(
                Reason::Invalid,
                format!("No list in the file decides how often this <{}> is shown.", element.name),
            );
        };
        match rows.all.get(copy) {
            Some(row) => Ok(row),
            None => no(Reason::NotFound, format!("There is no copy {copy} of this element.")),
        }
    }

    fn copy_items(&self, of: &[(usize, &Row)]) -> Result<Step, No> {
        let mut done = HashSet::new();
        let mut changes = vec![];
        for (node, row) in of {
            let item = &row.items[row.at];
            if done.insert(item.range.start) {
                let text = self.another(*node, &row.items, self, item, &mut vec![]);
                changes.push(self.append(&item.range, &text));
            }
        }
        Ok(self.counted(of, changes, &done, true))
    }

    /// Items of the file as it was, to go with those that are there now, and the space before the last.
    fn items_of(
        &self,
        node: usize,
        there_now: &[Listed],
        was: &Doc,
        from: &[Copy],
        sample: Option<&str>,
    ) -> Result<(Vec<String>, String), No> {
        let mut given = vec![];
        let mut gap = String::new();
        let mut all = vec![];
        for one in from {
            let Some(there) = was.tree.find(&one.id) else {
                return no(Reason::NotFound, "What was copied cannot be found any more.");
            };
            let there = was.row(there, one.copy, one.sample.as_deref().or(sample))?;
            let item = &there.items[there.at];
            all.push(self.another(node, there_now, was, item, &mut given));
            gap = was.gap_before(item.range.start);
        }
        if all.is_empty() {
            return no(Reason::Invalid, "Name at least one copy.");
        }
        Ok((all, gap))
    }

    fn rows_in(&self, node: usize, sample: Option<&str>) -> Option<&Rows> {
        let mut all = self.tree.nodes[node].rows.iter();
        Some(&all.find(|(of, _)| of.is_none() || of.as_deref() == sample)?.1)
    }

    /// Whether the lists that a loop goes through have nothing in them.
    fn is_emptied(&self, node: usize, sample: Option<&str>) -> bool {
        self.rows_in(node, sample).is_some_and(|r| r.all.is_empty() && !r.lists.is_empty())
    }

    /// The list that something copied goes back into, when all of them have nothing in them. In a loop
    /// in a loop there is one for each round around it, and then it is the one in the same place.
    fn list_for(
        &self,
        node: usize,
        was: &Doc,
        from: &[Copy],
        sample: Option<&str>,
    ) -> Option<Range<usize>> {
        let lists = &self.rows_in(node, sample)?.lists;
        if lists.iter().all(|list| *list == lists[0]) {
            return lists.first().cloned();
        }
        let of = |one: &Copy| {
            let sample = one.sample.as_deref().or(sample);
            let there = was.tree.find(&one.id)?;
            let list = &was.row(there, one.copy, sample).ok()?.list;
            let before = &was.rows_in(there, sample)?.lists;
            let at = before.iter().position(|l| l == list)?;
            (before.len() == lists.len()).then_some(at)
        };
        let at = of(from.first()?)?;
        from.iter().all(|one| of(one) == Some(at)).then(|| lists[at].clone())
    }

    /// Items of the file as it was, in a list that has none.
    fn fill_list(
        &self,
        node: usize,
        was: &Doc,
        from: &[Copy],
        sample: Option<&str>,
    ) -> Result<Step, No> {
        let Some(list) = self.list_for(node, was, from, sample) else {
            return no(Reason::Invalid, "There are several empty lists that this could go into.");
        };
        let (all, gap) = self.items_of(node, &[], was, from, sample)?;
        // Only a comment can stand in a list that has no items.
        let kept = self.text[list.start + 1..list.end - 1].trim_end();
        let text = if gap == " " && kept.is_empty() {
            all.join(", ")
        } else {
            let line = &self.text[self.line_start(list.start)..list.start];
            let indent = &line[..line.len() - line.trim_start().len()];
            let step = if gap.ends_with('\t') { "\t" } else { "  " };
            let each: String =
                all.iter().map(|i| format!("{}{indent}{step}{i},", self.eol())).collect();
            format!("{kept}{each}{}{indent}", self.eol())
        };
        let mut step = self.step(vec![(list.start + 1..list.end - 1, text)]);
        let more = all.len();
        step.check = Some(Box::new(move |tree| rounds(&tree.nodes[node].rows) >= more));
        Ok(step)
    }

    /// Items of the file as it was, after one that is there.
    fn paste_items(
        &self,
        of: &[(usize, &Row)],
        was: &Doc,
        from: &[Copy],
        sample: Option<&str>,
    ) -> Result<Step, No> {
        let (node, row) = of[0];
        let (all, _) = self.items_of(node, &row.items, was, from, sample)?;
        let gap = self.gap_before(row.items[row.at].range.start);
        let change = self.append(&row.items[row.at].range, &all.join(&format!(",{gap}")));
        let mut step = self.step(vec![change]);
        let before = rounds(&self.tree.nodes[node].rows);
        let more = all.len();
        step.check = Some(Box::new(move |tree| rounds(&tree.nodes[node].rows) >= before + more));
        Ok(step)
    }

    fn remove_items(&self, of: &[(usize, &Row)]) -> Result<Step, No> {
        let mut lists: BTreeMap<usize, (&Row, HashSet<usize>)> = BTreeMap::new();
        for (_, row) in of {
            lists.entry(row.list.start).or_insert((row, HashSet::new())).1.insert(row.at);
        }
        let mut done = HashSet::new();
        let mut changes = vec![];
        for (row, gone) in lists.values() {
            let Row { list, items, .. } = row;
            done.extend(gone.iter().map(|at| items[*at].range.start));
            if gone.len() == items.len() {
                changes.push((list.start + 1..list.end - 1, String::new()));
                continue;
            }
            let mut at = 0;
            while at < items.len() {
                if !gone.contains(&at) {
                    at += 1;
                    continue;
                }
                let end = (at..items.len()).find(|i| !gone.contains(i)).unwrap_or(items.len());
                let run = items[at].range.start..items[end - 1].range.end;
                changes.push((
                    match (at.checked_sub(1), items.get(end)) {
                        _ if let Some(lines) = self.whole_lines(&run) => lines,
                        (_, Some(next)) => run.start..next.range.start,
                        (Some(before), None) => items[before].range.end..run.end,
                        (None, None) => list.start + 1..list.end - 1,
                    },
                    String::new(),
                ));
                at = end;
            }
        }
        Ok(self.counted(of, changes, &done, false))
    }

    /// The change of some lists, and a proof that the loops of `of` go through that many items more or less.
    fn counted(
        &self,
        of: &[(usize, &Row)],
        changes: Vec<Change>,
        items: &HashSet<usize>,
        more: bool,
    ) -> Step {
        let wanted = |(node, _): &(usize, &Row)| {
            let rows = &self.tree.nodes[*node].rows;
            let all = rows.iter().flat_map(|(_, rows)| &rows.all);
            let some = all.filter(|r| items.contains(&r.items[r.at].range.start)).count();
            let all = rounds(rows);
            (*node, if more { all + some } else { all - some })
        };
        let wanted: Vec<(usize, usize)> = of.iter().map(wanted).collect();
        let mut step = self.step(changes);
        step.check = Some(Box::new(move |tree| {
            wanted.iter().all(|(node, wanted)| rounds(&tree.nodes[*node].rows) == *wanted)
        }));
        step
    }

    /// An item of `from` once more, for a list that has `items`. What only its key is for gets another value when
    /// one there, or one of `given`, has that.
    fn another(
        &self,
        node: usize,
        items: &[Listed],
        from: &Doc,
        item: &Listed,
        given: &mut Vec<String>,
    ) -> String {
        let text = &from.text[item.range.clone()];
        let key =
            self.attr_index(node, "key").and_then(|i| match &self.tree.nodes[node].attrs[i] {
                Attr::Named { value, .. } => match &value.setting {
                    Setting::Code(code) => code.rsplit('.').next().map(str::to_string),
                    Setting::Value(_) => None,
                },
                Attr::Spread { .. } => None,
            });
        let value = |item: &Listed| {
            let (_, range) = item.fields.iter().find(|(name, _)| Some(name) == key.as_ref())?;
            Some(range.clone())
        };
        let Some(range) = value(item) else { return text.into() };
        // Words that people read stay as they are.
        let shown = from
            .tree
            .nodes
            .iter()
            .flat_map(|n| &n.data)
            .any(|s| s.part.is_some() && s.written.iter().flatten().any(|w| w.range == range));
        if shown {
            return text.into();
        }
        let there = items.iter().filter_map(&value).map(|range| self.text[range].to_string());
        let all: Vec<String> = there.chain(given.iter().cloned()).collect();
        let was = &from.text[range.clone()];
        let new = if !all.iter().any(|a| a == was) {
            was.to_string()
        } else if let Ok(number) = was.parse::<u64>() {
            let most = all.iter().filter_map(|n| n.parse().ok()).max().unwrap_or(number);
            most.saturating_add(1).to_string()
        } else if let Some(quote) = was.chars().next().filter(|c| "'\"`".contains(*c)) {
            let words = was.trim_matches(quote);
            let number = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
            let stem = words.rsplit_once('-').filter(|(_, n)| number(n)).map_or(words, |(s, _)| s);
            (2..)
                .map(|n| format!("{quote}{stem}-{n}{quote}"))
                .find(|new| !all.contains(new))
                .expect("one of them is free")
        } else {
            return text.into();
        };
        given.push(new.clone());
        let (start, end) = (range.start - item.range.start, range.end - item.range.start);
        format!("{}{new}{}", &text[..start], &text[end..])
    }

    /// A new field for each item with what `node`, in what a loop draws, shows of it.
    fn field_like(&self, node: usize) -> Result<(Step, String), No> {
        let element = &self.tree.nodes[node];
        let from_code = || {
            no(
                Reason::FromCode,
                format!("What this <{}> shows cannot be copied for each item.", element.name),
            )
        };
        let units = &self.tree.containers[element.container].units;
        let one = units.iter().filter(|u| u.kind == UnitKind::Code).count() == 1;
        let source = element.data.iter().find(|s| s.part == Some(0) && s.each);
        let (Some(source), Some(parent), true) = (source, element.parent, one) else {
            return from_code();
        };
        let Some(values) = source.written.iter().cloned().collect::<Option<Vec<_>>>() else {
            return from_code();
        };
        let all = self.tree.nodes[parent].rows.first().map(|(_, rows)| &rows.all);
        if all.is_none_or(|all| all.len() != values.len()) {
            return from_code();
        }
        self.new_field(parent, |copy| values.get(copy).map(|w| self.text[w.range.clone()].into()))
    }

    /// An element like another with `inside` in it. See [`Edit::InsertLike`].
    fn made_like(&self, node: usize, inside: &str, cells: bool) -> String {
        const OWN: [&str; 7] =
            ["id", "key", "ref", "data-dc-id", "data-name", "children", "dangerouslySetInnerHTML"];
        let tag = |node: usize, own: &[&str], inside: &str| {
            let element = &self.tree.nodes[node];
            let kept = element.attrs.iter().filter(|a| match a {
                Attr::Named { name, .. } => !OWN.contains(&&**name) && !own.contains(&&**name),
                Attr::Spread { .. } => true,
            });
            let attrs: String =
                kept.map(|a| format!(" {}", &self.text[a.range().clone()])).collect();
            format!("<{0}{attrs}>{inside}</{0}>", element.name)
        };
        if !cells {
            return tag(node, &["colSpan", "rowSpan"], inside);
        }
        let within =
            (0..self.tree.nodes.len()).filter(|i| self.tree.nodes[*i].parent == Some(node));
        let each: String = within.map(|i| format!("\n  {}", tag(i, &[], ""))).collect();
        tag(node, &[], &format!("{each}\n"))
    }

    /// Let the one piece of code in an element be `code`.
    fn say(&self, node: usize, code: &str) -> Step {
        let units = &self.tree.containers[self.tree.nodes[node].container].units;
        let at = units.iter().find(|u| u.kind == UnitKind::Code).expect("the one that was copied");
        self.step(vec![(at.range.clone(), format!("{{{code}}}"))])
    }

    /// A field that no item has yet in each item that a loop draws `node` for, and how the code in the loop
    /// calls it. `code` gives what it is for each round of the loop.
    fn new_field(
        &self,
        node: usize,
        code: impl Fn(usize) -> Option<String>,
    ) -> Result<(Step, String), No> {
        let element = &self.tree.nodes[node];
        let from_code = || {
            no(
                Reason::FromCode,
                format!("No list in the file has something for each <{}>.", element.name),
            )
        };
        let taken = |name: &str| {
            let word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
            self.text.split(|c| !word(c)).any(|w| w == name)
        };
        let name = (1..)
            .map(|n| if n == 1 { "column".to_string() } else { format!("column{n}") })
            .find(|name| !taken(name))
            .expect("one of them is free");
        let mut done = HashSet::new();
        let mut changes = vec![];
        for (_, rows) in &element.rows {
            for (round, row) in rows.all.iter().enumerate() {
                let item = &row.items[row.at];
                if !done.insert(item.range.start) {
                    continue;
                }
                let (Some(last), Some(code)) = (&item.last, code(round)) else {
                    return from_code();
                };
                changes.push(self.append(last, &format!("{name}: {code}")));
            }
        }
        if changes.is_empty() {
            return from_code();
        }
        let says = match &element.item {
            ItemName::Whole(item) => format!("{item}.{name}"),
            ItemName::Fields(at) => {
                let space =
                    if self.text[*at..].starts_with(char::is_whitespace) { "" } else { " " };
                changes.push((*at..*at, format!(" {name},{space}")));
                name
            }
            ItemName::None => return from_code(),
        };
        Ok((self.step(changes), says))
    }

    fn group(
        &self,
        mut nodes: Vec<usize>,
        style: &Map<String, Value>,
        tag: GroupTag,
        name: Option<&str>,
    ) -> Result<Step, No> {
        nodes.sort_unstable();
        nodes.dedup();
        let Some(first) = nodes.first().copied() else {
            return no(Reason::Invalid, "Choose at least one element to group.");
        };
        let container = self.parent_of(first)?;
        for node in &nodes[1..] {
            if self.parent_of(*node)? != container {
                return no(Reason::Invalid, "Only elements with the same parent can be grouped.");
            }
        }
        let style: Map<String, Value> = style
            .iter()
            .filter(|(_, value)| !value.is_null())
            .map(|(name, value)| (name.clone(), tidy(value)))
            .collect();
        if let Some(name) = name {
            self.free(name, None)?;
        }
        let (tag, anchor) = match tag {
            GroupTag::Div => ("div", first),
            GroupTag::G => ("g", *nodes.last().expect("there is a first")),
        };
        let mut open = format!("<{tag}");
        if let Some(name) = name {
            open += &format!(" {ID_ATTR}=\"{name}\"");
        }
        if !style.is_empty() {
            open += &format!(" style={{{}}}", write_js(&Value::Object(style), self.quote()));
        }
        open.push('>');
        let start = self.tree.nodes[anchor].range.start;
        let (eol, indent) = (self.eol(), self.indent(start));
        let inner = format!("{indent}{}", self.indent_step());
        let mut wrapped = open;
        let mut step = self.step(vec![]);
        let key = step.plan.key();
        let planned = PlannedNode { key, name: tag.into(), start };
        let children = nodes.iter().map(|n| Child::Element(*n)).collect();
        let around = PlannedBox { key: step.plan.key(), start, children };
        let mut block = Block { nodes: vec![planned], boxes: vec![around] };
        let place = step.plan.place_of(container, anchor);
        // The others that stood before it are in it by then.
        let place = if anchor == first { place } else { place + 1 - nodes.len() };
        for node in &nodes {
            let range = &self.tree.nodes[*node].range;
            wrapped += &format!("{eol}{inner}{}", self.reindented(range, &inner, vec![]));
            if *node != anchor {
                step.changes.push(self.cut(range));
            }
            let taken = step.plan.take(&self.tree, *node, container);
            block.nodes.extend(taken.nodes);
            block.boxes.extend(taken.boxes);
        }
        wrapped += &format!("{eol}{indent}</{tag}>");
        step.changes.push((self.tree.nodes[anchor].range.clone(), wrapped));
        step.plan.put(block, container, place, start);
        step.plan.created = Some(key);
        Ok(step)
    }

    fn ungroup(&self, node: usize) -> Result<Step, No> {
        let container = self.parent_of(node)?;
        let element = &self.tree.nodes[node];
        let name = &element.name;
        if !name.starts_with(|c: char| c.is_ascii_lowercase()) || name.contains('.') {
            return no(
                Reason::Placement,
                format!("<{name}> is a component, and its children may not work without it."),
            );
        }
        let code = |a: &Attr| match a {
            Attr::Named { value, .. } => matches!(value.setting, Setting::Code(_)),
            Attr::Spread { .. } => true,
        };
        if element.attrs.iter().any(code) {
            return no(
                Reason::FromCode,
                format!(
                    "This <{name}> has props that code works out, which ungrouping would lose."
                ),
            );
        }
        let units = &self.tree.containers[element.container].units;
        // An image or a line is all there is of it. Only a bare box leaves nothing to miss.
        let unseen =
            |a: &Attr| matches!(a, Attr::Named { name, .. } if name == ID_ATTR || name == "key");
        let bare = (name == "div" || name == "g") && element.attrs.iter().all(unseen);
        if !bare && !units.iter().any(Unit::shows) {
            return no(
                Reason::Invalid,
                format!("This <{name}> has nothing inside it to ungroup. Remove it instead."),
            );
        }
        let mut kept = units.iter().filter(|u| u.kind != UnitKind::Nothing);
        let mut step = self.step(vec![]);
        let children = std::mem::take(step.plan.children(element.container));
        step.changes.push(match (kept.next(), kept.next_back()) {
            (None, _) => self.cut(&element.range),
            (Some(first), last) => {
                let inside = first.range.start..last.unwrap_or(first).range.end;
                let raw = &self.text[inside.clone()];
                let start = inside.end - raw.trim_start().len();
                let inside = start..start + raw.trim().len();
                let indent = self.indent(element.range.start);
                (element.range.clone(), self.reindented(&inside, indent, vec![]))
            }
        });
        let place = step.plan.place_of(container, node);
        step.plan.children(container).splice(place..=place, children);
        step.plan.nodes.retain(|n| n.key != node);
        step.plan.boxes.retain(|b| b.key != element.container);
        Ok(step)
    }

    fn insert(&self, parent: usize, index: usize, jsx: &str) -> Result<Step, No> {
        let text = jsx.trim();
        let parsed = parse("the new element", text).map_err(|errors| No {
            reason: Reason::Invalid,
            message: format!("The new element does not parse. {errors}"),
        })?;
        let single = matches!(&parsed.module.body[..], [ModuleItem::Stmt(Stmt::Expr(s))]
            if matches!(&*s.expr, Expr::JSXElement(_)));
        let new = Doc { text: text.to_string(), tree: Tree::new("the new element", text, &parsed) };
        let whole = new.tree.nodes.first().is_some_and(|n| n.range == (0..text.len()));
        if !single || !whole {
            return no(Reason::Invalid, "Give one JSX element to add.");
        }
        for element in &new.tree.nodes {
            let base = element.name.split('.').next().unwrap_or_default();
            let component = element.name.contains('.') || base.starts_with(char::is_uppercase);
            if component && !self.tree.declared.contains(base) {
                return no(Reason::Scope, format!("{base} has to be imported in this file first."));
            }
        }
        let target = self.target(self.tree.nodes[parent].container, index, &[])?;
        let mut step = self.step(vec![]);
        let block = Plan::new(&new.tree).copy(&(0..text.len()));
        let block = step.plan.renew(block);
        step.plan.created = Some(block.nodes[0].key);
        self.put(&mut step, &target, block, |indent| {
            new.reindented(&(0..text.len()), indent, vec![])
                .replace("\r\n", "\n")
                .replace('\n', self.eol())
        });
        Ok(step)
    }

    // Lines

    fn line_start(&self, at: usize) -> usize {
        self.text[..at].rfind('\n').map_or(0, |i| i + 1)
    }

    /// The end of the line at `at`, before its line break.
    fn line_end(&self, at: usize) -> usize {
        self.text[at..].find('\n').map_or(self.text.len(), |i| at + i)
    }

    fn eol(&self) -> &'static str {
        if self.text.contains("\r\n") { "\r\n" } else { "\n" }
    }

    fn indent(&self, at: usize) -> &str {
        let line = &self.text[self.line_start(at)..at];
        &line[..line.len() - line.trim_start_matches([' ', '\t']).len()]
    }

    /// One level of indentation, as the file has it.
    fn indent_step(&self) -> String {
        let first = self.text.lines().find_map(|line| {
            let indent = &line[..line.len() - line.trim_start_matches([' ', '\t']).len()];
            (!indent.is_empty() && indent.len() < line.trim_end().len()).then_some(indent)
        });
        match first {
            Some(indent) if indent.starts_with('\t') => "\t".into(),
            Some(indent) if matches!(indent.len(), 2..=4) => indent.into(),
            _ => "  ".into(),
        }
    }

    /// Take a range out, with its whole lines when nothing else is on them.
    fn cut(&self, range: &Range<usize>) -> Change {
        let (start, end) = (self.line_start(range.start), self.line_end(range.end));
        let alone = self.text[start..range.start].trim().is_empty()
            && self.text[range.end..end].trim().is_empty()
            && end < self.text.len();
        (if alone { start..end + 1 } else { range.clone() }, String::new())
    }

    /// The text of a range, moved to another indentation. Lines inside a template literal or a
    /// string stay as they are, since their spaces are part of a value.
    pub fn reindented(&self, range: &Range<usize>, to: &str, mut changes: Vec<Change>) -> String {
        let from = self.indent(range.start);
        for (i, _) in self.text[range.clone()].match_indices('\n') {
            let line = range.start + i + 1;
            let part_of_value = self.tree.verbatim.iter().any(|v| v.start < line && line < v.end);
            let covered = changes.iter().any(|(c, _)| c.start < line && line <= c.end);
            if !part_of_value && !covered && self.text[line..range.end].starts_with(from) {
                changes.push((line..line + from.len(), to.to_string()));
            }
        }
        for (change, _) in &mut changes {
            *change = change.start - range.start..change.end - range.start;
        }
        splice(&self.text[range.clone()], changes).expect("lines and props do not overlap")
    }

    /// The quote this file uses in code.
    fn quote(&self) -> char {
        let import = self.text.lines().find(|l| l.starts_with("import "));
        if import.is_some_and(|l| l.contains('\'')) { '\'' } else { '"' }
    }

    fn quoted(&self, text: &str) -> String {
        write_js(&Value::from(text), self.quote())
    }
}

fn tweaks(tree: &Tree) -> impl Iterator<Item = (Option<String>, Setting)> {
    let entries = tree.tweaks.iter().flat_map(|object| &object.entries);
    entries.map(|e| (e.name.clone(), e.setting.clone()))
}

/// The value that takes a prop or a style property away.
const NOTHING: Setting = Setting::Value(Value::Null);

/// Numbers the way the tree reads them, so `12.0` is written and compared as `12`.
fn tidy(value: &Value) -> Value {
    match value {
        Value::Number(n) => n.as_f64().and_then(number).unwrap_or(Value::Null),
        Value::Array(items) => items.iter().map(tidy).collect(),
        Value::Object(map) => map.iter().map(|(k, v)| (k.clone(), tidy(v))).collect(),
        other => other.clone(),
    }
}

fn is_identifier(name: &str) -> bool {
    let start = |c: char| c.is_ascii_alphabetic() || matches!(c, '_' | '$');
    name.starts_with(start) && name.chars().all(|c| start(c) || c.is_ascii_digit())
}

/// The year, month and day of a date as `new Date` takes them.
fn write_day(value: &Value) -> Option<String> {
    day_of(value).map(|(year, month, day)| format!("{year}, {}, {day}", month - 1))
}

/// Plain data as JavaScript.
pub(crate) fn write_js(value: &Value, quote: char) -> String {
    match value {
        Value::String(s)
            if quote == '\'' && !s.contains(['\'', '\\']) && !s.contains(char::is_control) =>
        {
            format!("'{s}'")
        }
        Value::Array(items) => {
            let items: Vec<String> = items.iter().map(|v| write_js(v, quote)).collect();
            format!("[{}]", items.join(", "))
        }
        Value::Object(map) if map.is_empty() => "{}".into(),
        Value::Object(_) if day_of(value).is_some() => {
            format!("new Date({})", write_day(value).unwrap_or_default())
        }
        Value::Object(map) => {
            let entry = |(name, value): (&String, &Value)| {
                let key = if is_identifier(name) {
                    name.clone()
                } else {
                    write_js(&Value::from(name.as_str()), quote)
                };
                format!("{key}: {}", write_js(value, quote))
            };
            format!("{{ {} }}", map.iter().map(entry).collect::<Vec<_>>().join(", "))
        }
        other => other.to_string(),
    }
}

fn write_setting(setting: &Setting, quote: char) -> String {
    match setting {
        Setting::Value(value) => write_js(value, quote),
        Setting::Code(code) => code.clone(),
    }
}

fn write_attr(name: &str, setting: &Setting, quote: char) -> String {
    let value = match setting {
        Setting::Value(value) => value,
        Setting::Code(code) => return format!("{name}={{{code}}}"),
    };
    match value {
        Value::Bool(true) => name.to_string(),
        Value::String(s) if !s.contains(['"', '&', '\\']) && !s.contains(char::is_control) => {
            format!("{name}=\"{s}\"")
        }
        other => format!("{name}={{{}}}", write_js(other, quote)),
    }
}

/// Words as JSX text, or as a string in braces when plain JSX would change them. `start` and `end`
/// say whether a space there would be kept.
fn write_text(text: &str, start: bool, end: bool) -> String {
    let entity = text
        .match_indices('&')
        .any(|(i, _)| text[i + 1..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '#'));
    let lost = (!start && text.starts_with(' ')) || (!end && text.ends_with(' '));
    let blank = !text.is_empty() && text.trim().is_empty();
    let plain = !text.contains(['{', '}', '<', '>', '\n', '\r', '\t']) && !entity;
    if plain && !lost && !blank && shown_text(text) == text {
        text.to_string()
    } else {
        format!("{{{}}}", Value::from(text))
    }
}
