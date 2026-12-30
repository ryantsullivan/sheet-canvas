//! How a change of Claude's lands: in the workbook at once, or as a suggestion.
//!
//! A person sees a sheet take shape while Claude builds it. Once it has content of theirs, or the
//! workbook is in review, a change waits for them as a suggestion. A changed formula on such a sheet
//! always does, since it can move every number after it.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde_json::{Map as Json, Value};
use sheet_model::cells::{Content, SheetCells};
use sheet_model::files::Proposed;
use yrs::TransactionMut;

use crate::comments::ai;
use crate::data::suggested_pivots;
use crate::session::meets;
use crate::suggest::{Change, Need, Stamp, Uses, Why, is_table};
use crate::target;
use crate::{Draft, Place, Refused, Session};

/// What a tool changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// What cells hold.
    Content,
    /// How they look, names, charts and dashboards.
    Around,
    /// What is shown of the workbook, as a person does with a dashboard's filters.
    View,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    /// By the rules.
    Open,
    /// The rules say that it is a suggestion.
    Turned,
    Direct,
    Suggest,
}

/// One change that Claude asks for, without what it changes.
#[derive(Clone, Debug)]
pub struct Call {
    pub version: String,
    pub(crate) why: Why,
    pub(crate) stamp: Stamp,
    kind: Kind,
    /// Whether the call says itself that it is direct or a suggestion.
    asked: Option<bool>,
    way: Cell<Way>,
    /// For a step that is tried on a copy.
    trial: Option<Trial>,
}

/// What a step on a copy did that decides how all of them land.
#[derive(Clone, Debug)]
struct Trial {
    /// The sheets that had content before.
    old: BTreeSet<String>,
    /// Whether it gave a formula there another result to give.
    formulas: Cell<bool>,
}

/// A tool that changes the workbook.
pub type Tool = fn(&mut Session, &mut TransactionMut, &Call, Value) -> Result<Value, Refused>;

impl Call {
    /// Takes what is about the call itself out of a tool's arguments.
    pub fn read(kind: Kind, args: &mut Json<String, Value>, stamp: Stamp) -> Result<Self, Refused> {
        let mut text = |key: &str| match args.shift_remove(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(text)) => Ok(Some(text)),
            Some(_) => Err(Refused(format!("`{key}` is text."))),
        };
        let version = text("version")?;
        let version = version.ok_or_else(|| {
            Refused("Give the `version` that came with your last reading or change.".into())
        })?;
        let asked = match text("mode")?.as_deref() {
            None => None,
            Some("direct") => Some(true),
            Some("suggest") => Some(false),
            Some(other) => {
                return Err(Refused(format!("`mode` is direct or suggest, not `{other}`.")));
            }
        };
        let batch = text("batch")?.map(|batch| batch.trim().to_string());
        let batch = batch.filter(|batch| !batch.is_empty());
        let why = Why { reason: text("reason")?.unwrap_or_default(), batch };
        Ok(Self { version, why, stamp, kind, asked, way: Cell::new(Way::Open), trial: None })
    }

    /// A change that is made at once, whatever the rules say.
    pub fn direct(version: &str) -> Self {
        let stamp = Stamp { author: ai(), now: String::new(), seed: 0 };
        Self {
            version: version.to_string(),
            why: Why::default(),
            stamp,
            kind: Kind::Content,
            asked: Some(true),
            way: Cell::new(Way::Direct),
            trial: None,
        }
    }

    /// A step on a copy of a workbook in which the sheets `old` had content before.
    pub(crate) fn trial(&self, version: &str, old: BTreeSet<String>) -> Self {
        let trial = Some(Trial { old, formulas: Cell::new(false) });
        Self { trial, stamp: self.stamp.clone(), ..Self::direct(version) }
    }

    /// Whether this step changed a formula that was there before.
    pub(crate) fn changed_formulas(&self) -> bool {
        self.trial.as_ref().is_some_and(|trial| trial.formulas.get())
    }

    pub(crate) fn suggests(&self) -> bool {
        self.way.get() == Way::Suggest
    }

    /// Refuses a change that has to be a suggestion, and notes that it does. `draft` holds the change,
    /// which is not made yet.
    pub(crate) fn decide(&self, places: &[Place], draft: &Draft) -> Result<(), Refused> {
        if let Some(trial) = &self.trial
            && (draft.sheets.is_empty() || draft.sheets.keys().any(|id| trial.old.contains(id)))
        {
            let changes = || !draft.moved && changes_formulas(draft.session(), places, draft);
            trial.formulas.set(draft.formulas.unwrap_or_else(changes));
        }
        if self.kind == Kind::View && changes_formulas(draft.session(), places, draft) {
            return Err(Refused(
                "Nothing was changed: a filter's cell holds a formula, which this would replace. Ask \
                 the person first."
                    .into(),
            ));
        }
        if self.way.get() == Way::Open && must_suggest(self, places, draft)? {
            self.way.set(Way::Turned);
            return Err(Refused("This change has to be a suggestion.".into()));
        }
        Ok(())
    }
}

/// Refuses to change a workbook that is approved.
pub fn not_approved(session: &Session) -> Result<(), Refused> {
    match session.files().book.get("state").and_then(Value::as_str) {
        Some("approved") => Err(Refused(
            "This workbook is approved, so nothing was changed. Ask the person whether to reopen it: \
             that is `state` in its workbook.json."
                .into(),
        )),
        _ => Ok(()),
    }
}

/// Makes a change, or a suggestion of it, whichever the workbook takes now.
pub fn land(
    session: &mut Session,
    txn: &mut TransactionMut,
    tool: impl Fn(&mut Session, &mut TransactionMut, &Call, Value) -> Result<Value, Refused>,
    call: &Call,
    args: Value,
) -> Result<Value, Refused> {
    session.sync_in(txn);
    not_approved(session)?;
    if call.kind == Kind::View {
        call.way.set(Way::Direct);
        return tool(session, txn, call, args);
    }
    let first = match call.asked {
        Some(false) => None,
        _ => Some(tool(session, txn, call, args.clone())),
    };
    match first {
        Some(Ok(done)) => return Ok(done),
        // What Claude names may be something that it only suggested so far.
        Some(Err(why)) if call.way.get() != Way::Turned => {
            let own = |open: &crate::suggest::Open| open.author.is_claude();
            if call.asked == Some(true) || !session.suggestions().iter().any(own) {
                return Err(why);
            }
            if call.why.reason.trim().is_empty() {
                let Refused(why) = why;
                return Err(Refused(format!(
                    "{why} If this goes on in what you only suggested so far, give a `reason` as well."
                )));
            }
        }
        _ => {}
    }
    call.way.set(Way::Suggest);
    tool(session, txn, call, args)
}

fn must_suggest(call: &Call, places: &[Place], draft: &Draft) -> Result<bool, Refused> {
    let session = draft.session();
    // A scenario names cells, but those keep their own values.
    let only_scenarios = draft.sheets.is_empty()
        && draft.book == session.files().book
        && !draft.parts.is_empty()
        && draft.parts.keys().all(|path| path.starts_with("scenarios/"));
    let files: Vec<Place>;
    let places = match only_scenarios {
        true => {
            files = places.iter().filter(|p| matches!(p, Place::Part(_))).cloned().collect();
            &files
        }
        false => places,
    };
    let field = |key: &str| session.files().book.get(key).and_then(Value::as_str);
    let mode = field("mode").unwrap_or("auto");
    let review = field("state").is_some_and(|state| state != "draft");
    let new = only_agrees(session, draft)
        || places.iter().all(|place| is_new(session, place)) && changes_only_new(session, draft);
    match call.asked {
        Some(true) if mode == "suggest" => {
            return Err(Refused(
                "This workbook takes suggestions only. Leave `mode` out, or ask the person to switch it."
                    .into(),
            ));
        }
        Some(true) if review && mode != "direct" => {
            return Err(Refused(
                "This workbook is in review, so changes are suggestions. Leave `mode` out, or ask the \
                 person whether to set its mode to direct."
                    .into(),
            ));
        }
        _ => {}
    }
    if call.asked == Some(true) || mode == "direct" {
        // Formulas that follow a column to its new name give what they gave.
        let changes = || !draft.moved && changes_formulas(session, places, draft);
        return Ok(!new && draft.formulas.unwrap_or_else(changes));
    }
    Ok(mode == "suggest" || review || !new || goes_on(session, places, draft))
}

/// Whether a change goes on in what Claude only suggested so far, which then stays a suggestion.
fn goes_on(session: &Session, places: &[Place], draft: &Draft) -> bool {
    let places = || places.iter().filter(|place| **place != Place::Part("styles.json".into()));
    let open = session.suggestions();
    let own = || open.iter().filter(|open| open.author.is_claude());
    // A sheet by the name of a suggested one would stand in its way.
    let mut added = own().flat_map(|open| &open.changes).filter_map(|fit| match &fit.change {
        Change::Sheet { sheet, name, .. } => Some((sheet, name.to_lowercase())),
        _ => None,
    });
    let is_there = |id: &String| session.files().sheets.contains_key(id);
    let adds = |(sheet, name): (&String, String)| {
        let mut new = draft.sheets.iter().filter(|(id, _)| !is_there(id));
        new.any(|(id, new)| {
            id == sheet || new.as_ref().is_some_and(|new| new.name.to_lowercase() == name)
        })
    };
    if added.any(adds) {
        return true;
    }
    // So would a name or a table by the name of one it suggested.
    let names = |book: &Json<String, Value>| -> BTreeSet<String> {
        let list = book.get("names").and_then(Value::as_array).into_iter().flatten();
        list.filter_map(|entry| text(entry, "name")).collect()
    };
    let there = names(&session.files().book);
    let tables = draft.parts.iter().filter(|(path, _)| is_table(path));
    let tables = tables.filter_map(|(path, new)| {
        let name = text(new.as_ref()?, "name")?;
        let old = session.files().parts.get(path).and_then(|old| text(old, "name"));
        (old.as_ref() != Some(&name)).then_some(name)
    });
    let added: BTreeSet<String> =
        names(&draft.book).into_iter().filter(|name| !there.contains(name)).chain(tables).collect();
    let brings = |fit: &crate::suggest::Fit| match &fit.change {
        Change::Other(Proposed::Name { after: Some(name), .. }) => {
            added.contains(&name.name.to_lowercase())
        }
        Change::Other(Proposed::File { file, after: Some(after), .. }) => {
            is_table(file) && text(after, "name").is_some_and(|name| added.contains(&name))
        }
        _ => false,
    };
    if own().flat_map(|open| &open.changes).any(brings) {
        return true;
    }
    // The same goes for a number format or a style that it suggested with another meaning.
    let styles = draft.parts.get("styles.json").and_then(Option::as_ref);
    let other = |open: &crate::suggest::Open| {
        open.changes.iter().any(|fit| match &fit.change {
            Change::Other(Proposed::Style { list, name, after, .. }) => {
                let entry = |file: Option<&Value>| file?.get(list)?.get(name).cloned();
                let new = entry(styles);
                let old = entry(session.files().parts.get("styles.json"));
                styles.is_some() && new != old && new != *after
            }
            _ => false,
        })
    };
    if own().any(other) {
        return true;
    }
    // A formula that reads what is only suggested shows an error until that is taken.
    let brought: BTreeSet<Need> =
        own().flat_map(|open| &open.changes).flat_map(|fit| fit.change.brings()).collect();
    if !brought.is_empty()
        && uses_in(session, draft).named.iter().any(|need| brought.contains(need))
    {
        return true;
    }
    // Nothing may stand where a suggested pivot or linked source puts its rows.
    if own().any(|open| open.changes_files(&["data/", "pivots/"]))
        && let Ok(with) = session.suggested()
    {
        let shown = with.blocks().iter().filter(|block| !session.blocks().contains(block));
        let shown: Vec<Place> =
            shown.map(|block| Place::Range(block.at.sheet.clone(), block.at.range)).collect();
        if shown.iter().any(|shown| places().any(|place| meets(shown, place))) {
            return true;
        }
    }
    let mut held = own().flat_map(|open| &open.changes).flat_map(|fit| fit.change.touched());
    held.any(|held| places().any(|place| meets(&held, place)))
}

/// What the formulas and files that a draft changes name.
fn uses_in(session: &Session, draft: &Draft) -> Uses {
    let mut out = Uses::default();
    for (id, new) in &draft.sheets {
        let Some(new) = new else { continue };
        let old = session.files().sheets.get(id);
        for (pos, line) in &new.cells {
            let was = old.and_then(|old| old.cells.get(pos));
            if let Content::Formula(formula) = &line.content
                && was.is_none_or(|was| was.content != line.content)
            {
                out.add_formula(formula);
            }
        }
    }
    for (path, new) in &draft.parts {
        if let Some(new) = new.as_ref().filter(|new| session.files().parts.get(path) != Some(new)) {
            out.add_file(path, new);
        }
    }
    let names = |book: &Json<String, Value>| {
        book.get("names").and_then(Value::as_array).cloned().unwrap_or_default()
    };
    let there = names(&session.files().book);
    for name in names(&draft.book).iter().filter(|name| !there.contains(name)) {
        out.add_formula(name.get("ref").and_then(Value::as_str).unwrap_or_default());
    }
    out
}

/// Whether all a draft does is note that the person agreed to the column types of a linked source.
fn only_agrees(session: &Session, draft: &Draft) -> bool {
    let without = |value: Option<&Value>| {
        let mut value = value?.clone();
        value.as_object_mut()?.shift_remove("confirmed");
        Some(value)
    };
    let agrees = |(path, new): (&String, &Option<Value>)| {
        let old = session.files().parts.get(path);
        old == new.as_ref()
            || path.starts_with("data/") && old.is_some() && without(old) == without(new.as_ref())
    };
    draft.sheets.is_empty() && !draft.parts.is_empty() && draft.parts.iter().all(agrees)
}

/// A field of a file that is a text, in lower case.
fn text(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_lowercase)
}

/// Whether a linked source is one that nobody agreed to yet and nothing in the workbook shows, neither
/// rows of it nor a pivot over it.
fn is_unused(session: &Session, part: &str) -> bool {
    let parts = &session.files().parts;
    let Some(source) = parts.get(part).filter(|_| part.starts_with("data/")) else { return false };
    let name = text(source, "name");
    let mut pivots = parts.iter().filter(|(path, _)| path.starts_with("pivots/"));
    source.get("confirmed") != Some(&Value::Bool(true))
        && text(source, "at").is_none()
        && name.as_ref().is_some_and(|name| still_new(session).is_free_name(name))
        && pivots.all(|(_, pivot)| text(pivot, "source") != name)
        && suggested_pivots(session).all(|pivot| Some(pivot.source.to_lowercase()) != name)
}

/// The sheets, files and names that are still being built, and that nothing else relies on yet.
#[derive(Default)]
pub(crate) struct StillNew {
    revision: u64,
    /// What there was to choose from.
    from: BTreeSet<String>,
    new: BTreeSet<String>,
    /// What finished sheets name, whether or not it is there.
    named: BTreeSet<Need>,
    /// Whether a finished sheet reads cells that no formula names.
    reads_any: bool,
}

impl StillNew {
    /// Whether nothing finished waits for a sheet, a name or a table that is not there yet.
    fn is_free(&self, need: &Need) -> bool {
        !self.reads_any && !self.named.contains(need)
    }

    fn is_free_file(&self, path: &str) -> bool {
        !self.named.contains(&Need::File(path.into()))
    }

    fn is_free_name(&self, name: &str) -> bool {
        let name = name.to_lowercase();
        let named = [Need::Word(name.clone()), Need::Call(name)];
        named.iter().all(|need| !self.named.contains(need))
    }
}

/// Whether a sheet shows nothing yet.
pub(crate) fn is_empty(session: &Session, id: &str) -> bool {
    let there = session.files().sheets.get(id);
    let shows = || session.blocks().iter().any(|block| block.at.sheet == id);
    // A dashboard or a chart is content as well, though it has no cells.
    let holds = || {
        session.files().parts.iter().any(|(path, value)| {
            (path.starts_with("dashboards/") || path.starts_with("charts/"))
                && sheet_under(session, path, value).as_deref() == Some(id)
        })
    };
    there.is_none_or(|sheet| sheet.cells.is_empty()) && !shows() && !holds()
}

/// What Claude can still change at once: what it is building and the sheets with nothing on them,
/// without those that something finished takes a value from.
fn still_new(session: &Session) -> Arc<StillNew> {
    let files = session.files();
    let names = session.names();
    let sheets = session.order().iter();
    let sheets = sheets.filter(|id| session.is_building(id) || is_empty(session, id)).cloned();
    // What is on a sheet or stands for a range of it is being built for as long as the sheet is.
    let parts = files.parts.iter().filter(|(path, _)| !session.theirs.has_part(path));
    let parts = parts.filter(|(path, value)| {
        let on = || sheet_under(session, path, value);
        session.is_building(path) || on().is_some_and(|id| session.is_building(&id))
    });
    let keys = names.iter().filter_map(|name| {
        let key = name_key(&name.name.to_lowercase());
        let on = || Some(target::plain(session, name.refers.trim_start_matches('=')).ok()?.sheet);
        let lasts = || session.has_built(&key) && on().is_some_and(|id| session.is_building(&id));
        (session.is_building(&key) || lasts()).then_some(key)
    });
    let from: BTreeSet<String> =
        sheets.chain(parts.map(|(path, _)| path.clone())).chain(keys).collect();
    let revision = session.revision();
    if let Some(known) = &*session.still_new.borrow()
        && known.revision == revision
        && known.from == from
    {
        return known.clone();
    }
    let (mut new, mut finds, mut reads_any) = (from.clone(), BTreeSet::new(), false);
    // What each sheet, file and name uses, and the files that are on a sheet.
    let mut uses: BTreeMap<String, Uses> = BTreeMap::new();
    let mut on: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (id, sheet) in &files.sheets {
        uses.entry(id.clone()).or_default().add_lines(sheet);
    }
    let apart = ["suggestions/", "comments/", "walkthroughs/", "styles.json"];
    for (path, value) in &files.parts {
        if !apart.iter().any(|folder| path.starts_with(folder)) {
            uses.entry(path.clone()).or_default().add_file(path, value);
            if let Some(id) = sheet_under(session, path, value) {
                on.entry(id).or_default().push(path.clone());
            }
        }
    }
    for name in &names {
        let key = name_key(&name.name.to_lowercase());
        uses.entry(key).or_default().add_formula(&name.refers);
    }
    // What a finished sheet uses is finished as well, and so on from there. A name, a scenario or a
    // chart that no sheet uses shows nobody anything yet.
    let sheets = session.order().iter();
    let known = Known::new(session);
    let mut next: Vec<String> = sheets.filter(|id| !new.contains(*id)).cloned().collect();
    let mut seen: BTreeSet<String> = next.iter().cloned().collect();
    while let Some(key) = next.pop() {
        let named = uses.remove(&key).map(|uses| uses.named).unwrap_or_default();
        // `INDIRECT` makes the reference as it runs, so it can be any.
        reads_any |= named.contains(&Need::Call("indirect".into()));
        let used: Vec<String> = named.iter().flat_map(|need| known.keys(need)).collect();
        finds.extend(named);
        for key in used.into_iter().chain(on.remove(&key).unwrap_or_default()) {
            if seen.insert(key.clone()) {
                new.remove(&key);
                next.push(key);
            }
        }
    }
    if reads_any {
        new.clear();
    }
    let known = Arc::new(StillNew { revision, from, new, named: finds, reads_any });
    session.still_new.replace(Some(known.clone()));
    known
}

/// The keys of the sheets, files and names that something in a formula or a file can stand for.
struct Known {
    sheets: BTreeMap<String, String>,
    tables: BTreeMap<String, String>,
}

impl Known {
    fn new(session: &Session) -> Self {
        let sheets = session.order().iter();
        let sheets = sheets.map(|id| (session.sheet_name(id).to_lowercase(), id.clone()));
        let tables = session.files().parts.iter().filter(|(path, _)| is_table(path));
        let tables = tables.filter_map(|(path, value)| Some((text(value, "name")?, path.clone())));
        Self { sheets: sheets.collect(), tables: tables.collect() }
    }

    fn keys(&self, need: &Need) -> Vec<String> {
        match need {
            Need::Id(id) | Need::File(id) => vec![id.clone()],
            Need::Sheet(name) => self.sheets.get(name).cloned().into_iter().collect(),
            Need::Word(name) | Need::Call(name) => {
                self.tables.get(name).cloned().into_iter().chain([name_key(name)]).collect()
            }
        }
    }
}

/// Whether a sheet is still being built: it shows nothing yet, or Claude is not done with it.
pub(crate) fn is_new_sheet(session: &Session, id: &str) -> bool {
    !session.files().sheets.contains_key(id) || still_new(session).new.contains(id)
}

/// The title of a workbook that nobody gave one yet.
pub const UNTITLED: &str = "Untitled workbook";

/// Whether a place that a change touches is still being built.
pub(crate) fn is_new(session: &Session, place: &Place) -> bool {
    match place {
        Place::Range(id, _) | Place::Sheet(id) => is_new_sheet(session, id),
        Place::Name(name) => {
            let there = session.names().iter().any(|n| n.name.to_lowercase() == *name);
            let still = still_new(session);
            !there && still.is_free_name(name) || still.new.contains(&name_key(name))
        }
        // What of it changes says whether it is.
        Place::Part(part) if part == "styles.json" => true,
        Place::Part(part) if part == "name" => {
            let title = session.files().book.get("name").and_then(Value::as_str);
            title.is_none_or(|title| title.is_empty() || title == UNTITLED)
        }
        Place::Part(part) => match part.strip_prefix("sheets/") {
            Some(file) => is_new_sheet(session, file.trim_end_matches(".json")),
            // One that somebody took away is no more Claude's than one that they changed.
            None if session.theirs.has_part(part) => false,
            None => {
                !session.files().parts.contains_key(part)
                    || still_new(session).new.contains(part)
                    || is_unused(session, part)
            }
        },
    }
}

/// Whether what a draft changes is on sheets that are still being built, and nothing that somebody else
/// did there meanwhile.
fn changes_only_new(session: &Session, draft: &Draft) -> bool {
    let parts = &session.files().parts;
    if !session.theirs.stay_in(draft) {
        return false;
    }
    // A column's new name reaches the formulas and names that use it, wherever they are.
    if draft.moved && draft.book != session.files().book {
        return false;
    }
    let sheets = &session.files().sheets;
    let mut filled = draft.sheets.iter().filter(|(id, new)| sheets.get(*id) != new.as_ref());
    let is_free = |new: &Option<SheetCells>| {
        let name = new.as_ref().map(|new| new.name.to_lowercase()).unwrap_or_default();
        still_new(session).is_free(&Need::Sheet(name))
    };
    if filled
        .any(|(id, new)| !is_new_sheet(session, id) || !sheets.contains_key(id) && !is_free(new))
    {
        return false;
    }
    let changed = draft.parts.iter().filter(|(path, new)| parts.get(*path) != new.as_ref());
    changed.into_iter().all(|(path, new)| {
        if session.theirs.has_part(path) {
            return false;
        }
        let old = parts.get(path);
        let name = || new.as_ref().and_then(|new| text(new, "name"));
        if old.is_none()
            && is_table(path)
            && name().is_some_and(|name| !still_new(session).is_free_name(&name))
        {
            return false;
        }
        // A tile can wait for a chart.
        if old.is_none() && !still_new(session).is_free_file(path) {
            return false;
        }
        // A source shows wherever a pivot over it does.
        if let Some(name) = old.filter(|_| path.starts_with("data/")).and_then(|s| text(s, "name"))
        {
            let pivots = parts.iter().filter(|(path, _)| path.starts_with("pivots/"));
            let mut over =
                pivots.filter(|(_, pivot)| text(pivot, "source").as_ref() == Some(&name));
            let is_new = |(path, pivot): (&String, &Value)| {
                sheet_under(session, path, pivot).is_none_or(|id| is_new_sheet(session, &id))
            };
            if !over.all(is_new) {
                return false;
            }
        }
        if path == "styles.json" {
            // One that is there already can show anywhere.
            let kept = ["formats", "styles"].iter().all(|list| {
                let had = old.and_then(|old| old.get(list)?.as_object()).into_iter().flatten();
                let has = new.as_ref().and_then(|new| new.get(list));
                had.into_iter().all(|(name, was)| has.and_then(|has| has.get(name)) == Some(was))
            });
            // So can one that comes with the kit.
            let formats = new.as_ref().and_then(|new| new.get("formats")?.as_object());
            let kept = kept
                && formats.into_iter().flatten().all(|(name, digits)| {
                    let had = old.and_then(|old| old.get("formats")?.get(name));
                    had == Some(digits) || !session.has_format(name)
                });
            return kept || session.order().iter().all(|id| is_new_sheet(session, id));
        }
        let on = [old, new.as_ref()].into_iter().flatten();
        let mut on = on.filter_map(|value| sheet_under(session, path, value));
        on.all(|id| is_new_sheet(session, &id))
    })
}

/// The sheet that a chart, table, pivot, linked source or dashboard is on.
pub(crate) fn sheet_under(session: &Session, path: &str, value: &Value) -> Option<String> {
    let (folder, file) = path.split_once('/')?;
    let at = |key: &str| {
        let at = value.get(key)?.as_str()?;
        Some(target::plain(session, at).ok()?.sheet)
    };
    match folder {
        "sheets" | "dashboards" => file.strip_suffix(".json").map(str::to_string),
        "charts" => Some(value.get("place")?.get("sheet")?.as_str()?.to_string()),
        "tables" => at("ref"),
        "pivots" | "data" => at("at"),
        _ => None,
    }
}

pub(crate) fn name_key(name: &str) -> String {
    format!("name:{name}")
}

/// What a new part of the workbook goes by while Claude builds it.
pub(crate) fn key_of(place: &Place) -> Option<String> {
    match place {
        Place::Range(id, _) | Place::Sheet(id) => Some(id.clone()),
        Place::Name(name) => Some(name_key(name)),
        Place::Part(part) if part == "styles.json" || part.starts_with("sheets/") => None,
        Place::Part(part) => Some(part.clone()),
    }
}

/// Whether a change writes over a formula, in a cell or behind a name.
pub(crate) fn changes_formulas(session: &Session, places: &[Place], draft: &Draft) -> bool {
    let in_cells = draft.sheets.iter().any(|(id, new)| {
        let new = new.as_ref().map(SheetCells::expand).unwrap_or_default();
        let sheet = session.files().sheets.get(id).map(SheetCells::expand).unwrap_or_default();
        let mut formulas =
            sheet.iter().filter(|(_, line)| matches!(line.content, Content::Formula(_)));
        formulas.any(|(pos, was)| new.get(pos).is_none_or(|line| line.content != was.content))
    });
    // A name's note, or whether it is watched, says nothing about its formula.
    let behind = |book: &Json<String, Value>, name: &str| -> Vec<String> {
        let list = book.get("names").and_then(Value::as_array).into_iter().flatten();
        let named = list.filter(|entry| text(entry, "name").as_deref() == Some(name));
        named.filter_map(|entry| Some(entry.get("ref")?.as_str()?.to_string())).collect()
    };
    in_cells
        || places.iter().any(|place| match place {
            Place::Name(name) => {
                let was = behind(&session.files().book, name);
                was.iter().any(|text| text.starts_with('=')) && was != behind(&draft.book, name)
            }
            _ => false,
        })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use serde_json::json;
    use yrs::{Doc, Transact};

    use super::*;
    use crate::session::tests::{files, open};
    use crate::{build, wire};

    struct Room {
        doc: Doc,
        session: Session,
        seed: u64,
    }

    const TWO: &str = "# sheet: Plan\nA1 1\nB1 =A1*2\n";

    fn room(cells: &str, book: Value) -> Room {
        let mut all = json!({"version": 1, "name": "Fleet", "sheets": [{"id": "plan"}]});
        all.as_object_mut().unwrap().extend(book.as_object().unwrap().clone());
        let (doc, session) = open(&files(&[("plan", cells)], all));
        Room { doc, session, seed: 0 }
    }

    impl Room {
        /// A call as it comes, on the version there is now.
        fn call(&mut self, tool: Tool, kind: Kind, args: Value) -> Result<Value, Refused> {
            self.seed += 1;
            let stamp = Stamp { author: ai(), now: "2026-12-22T10:00:00Z".into(), seed: self.seed };
            let Value::Object(mut args) = args else { panic!() };
            args.insert("version".into(), self.session.version().into());
            let call = Call::read(kind, &mut args, stamp)?;
            land(&mut self.session, &mut self.doc.transact_mut(), tool, &call, args.into())
        }

        fn write(&mut self, at: &str, values: Value, more: Value) -> Result<Value, Refused> {
            let mut args =
                json!({ "blocks": [{ "at": at, "values": values }], "reason": "Because" });
            args.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            self.call(build::write_range, Kind::Content, args)
        }

        /// Whether a write lands at once.
        fn at_once(&mut self, at: &str, values: Value, more: Value) -> bool {
            self.write(at, values, more).unwrap().get("suggestion").is_none()
        }

        /// Somebody else writes in the document.
        fn person(&mut self, map: &str, key: &str, text: &str) {
            let change = crate::Change {
                map: map.into(),
                key: key.into(),
                before: None,
                after: Some(text.into()),
            };
            wire::write(&mut self.doc.transact_mut(), &[change]);
            self.session.sync(&self.doc);
        }

        /// Somebody else takes something out of the document.
        fn gone(&mut self, map: &str, key: &str) {
            let before = self.session.wire().get(map, key).cloned();
            let change = crate::Change { map: map.into(), key: key.into(), before, after: None };
            wire::write(&mut self.doc.transact_mut(), &[change]);
            self.session.sync(&self.doc);
        }

        fn content(&self, at: &str) -> Content {
            self.session.cells("plan")[&at.parse().unwrap()].content.clone()
        }
    }

    #[test]
    fn a_sheet_is_built_at_once_around_what_somebody_else_types() {
        let no = || json!({});
        let mut room = room("# sheet: Plan\n", no());
        assert!(room.at_once("Plan!A1", json!(1), no()));
        assert!(room.at_once("Plan!A2", json!("=A1*2"), no()), "it goes on");
        assert!(room.at_once("Plan!A2", json!("=A1*3"), no()), "its own formula too");
        assert!(room.at_once("Costs!A1", json!(1), json!({"new_sheets": ["Costs"]})));

        room.person(&wire::cells_map("plan"), "r3/c1", r#"{"v":5}"#);
        assert!(room.at_once("Plan!A4", json!(1), no()), "the draft goes on");
        assert!(room.at_once("Plan!A1", json!(2), no()), "what they left is still Claude's");
        assert!(room.at_once("Plan!A3:B3", json!([[5, 9]]), no()), "it says the same there");
        for (at, values) in [("Plan!A3", json!(6)), ("Plan!A2:A4", json!([[1], [2], [3]]))] {
            assert!(!room.at_once(at, values, no()), "{at}");
        }
        assert_eq!(room.content("A3"), Content::Number(5.0));
        assert!(room.at_once("Costs!A2", json!("=A1"), no()));
    }

    #[test]
    fn what_somebody_else_took_back_is_free_again() {
        let mut room = room("# sheet: Plan\n", json!({}));
        assert!(room.at_once("Plan!A1", json!(1), json!({})));
        room.person(&wire::cells_map("plan"), "r3/c1", r#"{"v":5}"#);
        room.gone(&wire::cells_map("plan"), "r3/c1");
        assert!(room.at_once("Plan!A3", json!(1), json!({})));
        // What they cleared stays clear.
        room.gone(&wire::cells_map("plan"), "r1/c1");
        assert!(!room.at_once("Plan!A1", json!(1), json!({})));
    }

    #[test]
    fn a_cell_that_somebody_typed_into_a_filled_run_stays() {
        let mut room = room("# sheet: Plan\n", json!({}));
        assert!(room.at_once("Plan!A1", json!(1), json!({})));
        room.person(&wire::cells_map("plan"), "r1/c2", r#"{"f":"=A1*2","to":"r4/c2"}"#);
        for (at, free) in [("Plan!B3", false), ("Plan!B5", true)] {
            assert_eq!(room.at_once(at, json!(1), json!({})), free, "{at}");
        }
    }

    #[test]
    fn a_look_that_somebody_gave_a_cell_stays() {
        let mut room = room("# sheet: Plan\n", json!({}));
        assert!(room.at_once("Plan!A1", json!(1), json!({})));
        room.person(
            &wire::cells_map("plan"),
            "r1/c1",
            r#"{"v":1,"role":"input","format":"percent"}"#,
        );
        assert!(room.at_once("Plan!A1", json!(2), json!({})), "only its look is theirs");
        let mut look = |at: &str| {
            let args = json!({"cells": [{"range": at, "format": "integer"}], "reason": "Because"});
            let out = room.call(build::set_style, Kind::Around, args).unwrap();
            out.get("suggestion").is_none()
        };
        assert!(look("Plan!A2"));
        assert!(!look("Plan!A1"));
        room.person(&wire::cells_map("plan"), "r5/c1", r#"{"v":7,"role":"input"}"#);
        let args = json!({"cells": [{"range": "Plan!A5", "format": "integer"}]});
        let out = room.call(build::set_style, Kind::Around, args).unwrap();
        assert!(out.get("suggestion").is_none(), "they only typed there: {out}");
    }

    #[test]
    fn a_layout_that_somebody_changed_stays_and_the_rest_goes_on() {
        let mut room = room("# sheet: Plan\n", json!({}));
        assert!(room.at_once("Plan!A1", json!(1), json!({})));
        let sized = json!({"version": 1, "columns": [{"range": "A", "size": 90}]});
        room.person(wire::PARTS, "sheets/plan.json", &sized.to_string());
        assert!(room.at_once("Plan!A2", json!(1), json!({})));
        for (range, free) in [("C", true), ("A", false)] {
            let size = |draft: &mut Draft| {
                let columns = json!([{"range": "A", "size": if free { 90 } else { 50 }},
                    {"range": "C", "size": 70}]);
                draft.part("sheets/plan.json").insert("columns".into(), columns);
                assert_eq!(changes_only_new(draft.session(), draft), free, "{range}");
                Err::<(), _>(Refused("only a look".into()))
            };
            let _ = room.session.change(&mut room.doc.transact_mut(), size);
        }
    }

    #[test]
    fn a_chart_that_somebody_changed_or_took_away_is_theirs() {
        let mut room = room("# sheet: Plan\n", json!({}));
        let chart = |title: &str| {
            json!({"id": "one", "type": "bar", "title": title, "place": {"cell": "Plan!D1"},
                "series": [{"name": "Plan", "values": "Plan!A1:B1"}], "reason": "Because"})
        };
        assert!(room.at_once("Plan!A1", json!(1), json!({})));
        room.call(crate::show::add_chart, Kind::Around, chart("One")).unwrap();
        let mut theirs = room.session.files().parts["charts/one.json"].clone();
        theirs["title"] = "Mine".into();
        room.person(wire::PARTS, "charts/one.json", &theirs.to_string());
        let out = room.call(crate::show::add_chart, Kind::Around, chart("Two")).unwrap();
        assert!(out["suggestion"].is_string(), "{out}");
        assert!(room.at_once("Plan!A2", json!(1), json!({})), "the sheet goes on");
        room.gone(wire::PARTS, "charts/one.json");
        assert!(!is_new(&room.session, &Place::Part("charts/one.json".into())));
    }

    #[test]
    fn a_comment_keeps_only_the_cells_it_is_about() {
        let mut room = room("# sheet: Plan\n", json!({}));
        assert!(room.at_once("Plan!A1", json!(1), json!({})));
        let thread = json!({ "version": 1, "status": "open",
            "anchors": [{ "sheet": "plan", "from": ["r1", "c1"], "to": ["r3", "c1"], "a1": "A1:A3" }] });
        let said = json!([0, { "id": "c-1", "author": { "kind": "person", "name": "Sam" },
            "body": "Hm", "createdAt": "2026-12-22T10:00:00Z" }]);
        room.person(wire::PARTS, "comments/t-1.json", &thread.to_string());
        room.person(wire::COMMENTS, "t-1/c-1", &said.to_string());
        assert!(room.at_once("Plan!A2", json!(1), json!({})), "nothing was there yet");
        assert!(!room.at_once("Plan!A1", json!(2), json!({})));
    }

    #[test]
    fn a_draft_that_somebody_touched_ends_with_the_turn() {
        let mut room = room("# sheet: Plan\n", json!({}));
        assert!(room.at_once("Plan!A1", json!(1), json!({})));
        assert!(room.at_once("Costs!A1", json!(1), json!({"new_sheets": ["Costs"]})));
        room.person(&wire::cells_map("plan"), "r3/c1", r#"{"v":5}"#);
        // A turn that ended before the draft began ends nothing.
        room.session.turn_ended(Duration::from_secs(60));
        assert!(room.at_once("Plan!A4", json!(1), json!({})));
        room.session.turn_ended(Duration::ZERO);
        assert!(!room.at_once("Plan!A5", json!(1), json!({})));
        assert!(room.at_once("Costs!A2", json!(1), json!({})), "nobody touched this one");
    }

    #[test]
    fn typing_before_the_first_change_of_a_draft_leaves_it_whole() {
        for begins in [true, false] {
            let mut room = room("# sheet: Plan\n", json!({}));
            if begins {
                room.session.begin();
            }
            room.person(&wire::cells_map("plan"), "r1/c1", r#"{"v":"Mine"}"#);
            assert_eq!(room.at_once("Plan!A2", json!(1), json!({})), begins);
            assert!(!room.at_once("Plan!A1", json!("Plan"), json!({})));
        }
    }

    #[test]
    fn a_draft_that_was_asked_for_goes_around_what_is_there() {
        let mut room = room("# sheet: Plan\nA1 5\n", json!({}));
        assert!(!is_new_sheet(&room.session, "plan"));
        room.session.begin_asked();
        // However long it takes Claude to begin, and whatever turn ends before that.
        room.session.turn_ended(Duration::ZERO);
        room.person(&wire::cells_map("plan"), "r2/c1", r#"{"v":"Also mine"}"#);
        room.session.turn_ended(Duration::ZERO);
        assert!(room.at_once("Plan!B1", json!(1), json!({})));
        assert!(room.at_once("Plan!B2", json!("=B1*2"), json!({})));
        for at in ["Plan!A1", "Plan!A2"] {
            assert!(!room.at_once(at, json!("Claude's"), json!({})), "{at}");
        }
        room.session.turn_ended(Duration::ZERO);
        assert!(!room.at_once("Plan!B3", json!(1), json!({})), "the draft is done");
    }

    #[test]
    fn a_request_for_a_draft_ends() {
        let two = json!({"version": 1, "sheets": [{"id": "plan"}, {"id": "costs"}]});
        let sheets = [("plan", "# sheet: Plan\nA1 5\n"), ("costs", "# sheet: Costs\n")];
        let ends: [fn(&mut Room); 3] = [
            |room| {
                assert!(room.at_once("Costs!A1", json!(1), json!({})));
                assert!(room.at_once("Plan!B1", json!(1), json!({})), "the draft goes on");
                room.session.begin_asked();
                assert!(room.at_once("Costs!A2", json!(1), json!({})));
                room.session.turn_ended(Duration::ZERO);
            },
            |room| room.session.forget_asking(),
            |room| {
                room.session.still_asked(false);
                assert!(room.at_once("Plan!B1", json!(1), json!({})), "it was not sent yet");
                room.session.begin_asked();
                room.session.still_asked(true);
                room.session.forget_asking();
                // Another turn wrote something and ended.
                assert!(room.at_once("Costs!A1", json!(1), json!({})));
                room.session.turn_ended(Duration::ZERO);
                assert!(room.at_once("Plan!B2", json!(1), json!({})), "it still stands");
                room.session.begin_asked();
                room.session.still_asked(true);
                room.session.still_asked(false);
                room.session.turn_ended(Duration::ZERO);
            },
        ];
        for (nth, end) in ends.iter().enumerate() {
            let (doc, session) = open(&files(&sheets, two.clone()));
            let mut room = Room { doc, session, seed: 0 };
            room.session.begin_asked();
            room.person(&wire::cells_map("plan"), "r3/c1", r#"{"v":7}"#);
            end(&mut room);
            assert!(!room.at_once("Plan!C1", json!(1), json!({})), "{nth}");
        }
    }

    #[test]
    fn a_draft_leaves_the_look_the_sizes_and_the_name_of_what_is_there() {
        for (name, kept) in [("Plan", true), ("Sheet1", false)] {
            let mut room = room(&format!("# sheet: {name}\nA1 5\n"), json!({}));
            let sized = json!({"version": 1, "columns": [{"range": "A", "size": 50}]});
            room.person(wire::PARTS, "sheets/plan.json", &sized.to_string());
            room.person(&wire::cells_map("plan"), "r2/c1", r#"{"style":"input"}"#);
            room.session.begin_asked();
            let mut stays = |change: &dyn Fn(&mut Draft)| {
                let mut stays = false;
                let look = |draft: &mut Draft| {
                    change(draft);
                    stays = draft.session().theirs.stay_in(draft);
                    Err::<(), _>(Refused("only a look".into()))
                };
                let _ = room.session.change(&mut room.doc.transact_mut(), look);
                stays
            };
            for at in ["A1", "A2"] {
                assert!(
                    !stays(&|draft| {
                        let (at, sheet) = (at.parse().unwrap(), draft.sheet("plan").unwrap());
                        let mut line = sheet.cells[&at].clone();
                        line.style = Some("title".into());
                        sheet.set(at, Some(line));
                    }),
                    "{at}"
                );
            }
            let size = |size: u32| {
                move |draft: &mut Draft| {
                    let columns = json!([{"range": "A", "size": size}, {"range": "C", "size": 9}]);
                    draft.part("sheets/plan.json").insert("columns".into(), columns);
                }
            };
            assert!(stays(&size(50)) && !stays(&size(90)));
            let named = stays(&|draft| draft.sheet("plan").unwrap().name = "Budget".into());
            assert_eq!(named, !kept, "{name}");
        }
    }

    #[test]
    fn a_change_to_content_waits_and_shows_what_it_would_do() {
        let mut room = room(TWO, json!({"watched": ["Plan!B1"]}));
        let before = room.session.files().sheets.clone();
        let why = room.write("Plan!A1", json!(5), json!({"reason": ""})).unwrap_err().0;
        assert!(why.contains("needs a `reason`"), "{why}");
        let out = room.write("Plan!A1", json!(5), json!({"batch": "round"})).unwrap();
        assert_eq!(room.session.files().sheets, before);
        assert_eq!(out["suggested"], json!(["Plan!A1"]));
        assert_eq!(out["version"], room.session.version());
        let open = room.session.suggestions();
        assert_eq!(
            (&open[0].id, &*open[0].reason),
            (&out["suggestion"].as_str().unwrap().into(), "Because")
        );

        // It goes on from what it suggested, also on a sheet that is only suggested.
        room.write("X!A1", json!(1), json!({"new_sheets": ["X"], "mode": "suggest"})).unwrap();
        let more = room.write("X!A2", json!("=A1+1"), json!({})).unwrap();
        assert!(more.get("suggestion").is_some() && !more["changed"].is_null(), "{more}");
        assert_eq!(room.session.order().len(), 1);
        let why = room.write("Nowhere!A2", json!(1), json!({})).unwrap_err().0;
        assert!(why.contains("Nowhere"), "{why}");
        let why = room.write("Nowhere!A2", json!(1), json!({"reason": ""})).unwrap_err().0;
        assert!(why.contains("Nowhere") && why.contains("`reason`"), "{why}");
        // Nor does a sheet of the same name come beside the suggested one.
        let new = json!({"new_sheets": ["X"]});
        let same = room.write("X!A9", json!(1), new);
        assert!(same.is_err() || room.session.order().len() == 1, "{same:?}");
        assert_eq!(room.session.order().len(), 1);
    }

    #[test]
    fn a_sheet_that_starts_with_a_chart_is_still_being_built() {
        let book = json!({"version": 1, "sheets": [{"id": "plan"}, {"id": "charts"}]});
        let (doc, session) = open(&files(&[("plan", TWO), ("charts", "# sheet: Charts\n")], book));
        let mut room = Room { doc, session, seed: 0 };
        let chart = |id: &str| {
            json!({"id": id, "type": "bar", "title": "Plan", "place": {"cell": "Charts!A1"},
                "series": [{"name": "Plan", "values": "Plan!A1:B1"}]})
        };
        for id in ["one", "two", "one"] {
            let out = room.call(crate::show::add_chart, Kind::Around, chart(id)).unwrap();
            assert!(out.get("suggestion").is_none(), "{out}");
        }
        assert!(!is_new_sheet(&room.session, "plan"));
    }

    #[test]
    fn what_a_finished_sheet_reads_is_finished_as_well() {
        let book = json!({"version": 1, "sheets": [{"id": "plan"}, {"id": "inputs"}]});
        let (doc, session) = open(&files(&[("plan", TWO), ("inputs", "# sheet: Inputs\n")], book));
        let mut room = Room { doc, session, seed: 0 };
        let at =
            |cell: &str| json!({"names": [{"name": "Rate", "ref": cell}], "reason": "Because"});
        assert!(room.at_once("Inputs!B2:B3", json!([[1], [2]]), json!({})));
        for cell in ["Inputs!B2", "Inputs!B3"] {
            let out = room.call(build::name_range, Kind::Around, at(cell)).unwrap();
            assert!(out.get("suggestion").is_none(), "{out}");
        }
        // A person's sheet reads the name, and through it a cell of the sheet.
        let line = json!({"f": "=A1*Rate"}).to_string();
        let key = room.session.wire.axes("plan").key("D1".parse().unwrap());
        room.person(&wire::cells_map("plan"), &key, &line);
        room.session.sync(&room.doc);
        assert_eq!(room.session.cells("plan").len(), 3);
        let out = room.call(build::name_range, Kind::Around, at("Inputs!B2")).unwrap();
        assert!(out["suggestion"].is_string(), "{out}");
        assert!(!room.at_once("Inputs!B3", json!(5), json!({})));
    }

    #[test]
    fn a_pivot_that_a_finished_sheet_reads_finishes_its_filter() {
        let book = json!({"version": 1, "sheets": [{"id": "plan"}, {"id": "sums"}]});
        for (reads, at_once) in [("ByCity[Fare]", false), ("B1", true)] {
            let plan = format!("{TWO}D1 =SUM({reads})\n");
            let sheets = [("plan", &*plan), ("sums", "# sheet: Sums\n")];
            let (doc, session) = open(&files(&sheets, book.clone()));
            let mut room = Room { doc, session, seed: 0 };
            assert!(room.at_once("Sums!A1", json!("Harbour"), json!({})));
            let pivot = json!({"version": 1, "name": "ByCity", "source": "Trips", "at": "Sums!D1",
                "filters": [{"column": "City", "op": "equal", "value": {"ref": "Sums!A1"}}]});
            let put = |draft: &mut Draft| {
                *draft.part("pivots/by-city.json") = pivot.as_object().unwrap().clone();
                Ok(())
            };
            room.session.change(&mut room.doc.transact_mut(), put).unwrap();
            assert_eq!(room.at_once("Sums!A1", json!("River"), json!({})), at_once, "{reads}");
        }
    }

    #[test]
    fn a_name_that_nothing_uses_leaves_its_sheet_new() {
        let names = json!([{"name": "Rate", "ref": "Inputs!B2"}]);
        let book = json!({"version": 1, "names": names,
            "sheets": [{"id": "plan"}, {"id": "inputs"}]});
        let sheets = [("plan", TWO), ("inputs", "# sheet: Inputs\n")];
        let (doc, session) = open(&files(&sheets, book));
        let mut room = Room { doc, session, seed: 0 };
        assert!(room.at_once("Inputs!B2", json!(1), json!({})));
        assert!(room.at_once("Inputs!B3", json!(1), json!({})));
    }

    #[test]
    fn what_a_finished_formula_waits_for_is_suggested() {
        let named = json!({"names": [{"name": "Rate", "ref": "Plan!A1"}], "reason": "Because"});
        for (formula, name, sheet) in [
            ("=A1*Rate", false, true),
            ("=Costs!A1", true, false),
            ("=INDIRECT(\"Costs!A1\")", true, false),
        ] {
            let cells = format!("{TWO}D1 {formula}\n");
            let mut first = room(&cells, json!({}));
            let out = first.call(build::name_range, Kind::Around, named.clone()).unwrap();
            assert_eq!(out.get("suggestion").is_none(), name, "{formula}");
            let mut second = room(&cells, json!({}));
            let new = json!({"new_sheets": ["Costs"]});
            assert_eq!(second.at_once("Costs!A1", json!(1), new), sheet, "{formula}");
        }
    }

    #[test]
    fn a_name_like_that_of_a_suggested_table_waits_as_well() {
        let mut room = room(TWO, json!({}));
        let stamp = Stamp { author: ai(), now: "2026-12-22T10:00:00Z".into(), seed: 9 };
        let why = Why { reason: "The trips".into(), batch: None };
        let source = json!({"version": 1, "name": "Trips"});
        let link = |draft: &mut Draft| {
            *draft.part("data/trips.json") = source.as_object().unwrap().clone();
            Ok(())
        };
        let version = room.session.version();
        let mut txn = room.doc.transact_mut();
        room.session.propose(&mut txn, &version, (&why, &stamp), |_| Ok(vec![]), link).unwrap();
        drop(txn);
        let named = json!({"names": [{"name": "TRIPS", "ref": "Plan!A1"}], "reason": "Because"});
        let out = room.call(build::name_range, Kind::Around, named);
        assert!(out.is_err() || out.unwrap().get("suggestion").is_some());
        assert!(room.session.names().is_empty());
    }

    #[test]
    fn what_is_on_a_sheet_is_built_for_as_long_as_the_sheet() {
        let book = json!({"version": 1, "sheets": [{"id": "plan"}, {"id": "new"}]});
        let (doc, session) = open(&files(&[("plan", TWO), ("new", "# sheet: New\n")], book));
        let mut room = Room { doc, session, seed: 0 };
        let chart = |title: &str| {
            json!({"id": "one", "type": "bar", "title": title, "place": {"cell": "New!D1"},
                "series": [{"name": "Plan", "values": "Plan!A1:B1"}]})
        };
        let name = |cell: &str| json!({"names": [{"name": "Rate", "ref": cell}]});
        room.call(crate::show::add_chart, Kind::Around, chart("One")).unwrap();
        room.call(build::name_range, Kind::Around, name("New!A1")).unwrap();
        room.session.leave_alone(&["charts/one.json", "name:rate"]);
        let out = room.call(crate::show::add_chart, Kind::Around, chart("Two")).unwrap();
        assert!(out.get("suggestion").is_none(), "{out}");
        let out = room.call(build::name_range, Kind::Around, name("New!A2")).unwrap();
        assert!(out.get("suggestion").is_none(), "{out}");
    }

    #[test]
    fn a_formula_over_something_suggested_waits_with_it() {
        let mut room = room(&format!("{TWO}D1 =A1*Rate\n"), json!({}));
        let named = json!({"names": [{"name": "Rate", "ref": "Plan!A1"}], "reason": "Because"});
        let out = room.call(build::name_range, Kind::Around, named).unwrap();
        assert!(out["suggestion"].is_string(), "{out}");
        assert!(!room.at_once("Sum!A1", json!("=rate*2"), json!({"new_sheets": ["Sum"]})));
        assert!(room.at_once("Other!A1", json!("=1*2"), json!({"new_sheets": ["Other"]})));
    }

    #[test]
    fn a_chart_and_a_source_that_finished_work_waits_for_are_suggested() {
        let tile = json!({"version": 1, "tiles": [{"id": "a", "type": "chart", "chart": "one"}]});
        let chart = json!({"id": "one", "type": "bar", "title": "Plan", "reason": "Because",
            "series": [{"name": "Plan", "values": "Plan!A1:B1"}]});
        for waits in [false, true] {
            let mut room = room(TWO, json!({}));
            if waits {
                room.person(wire::PARTS, "dashboards/plan.json", &tile.to_string());
            }
            let out = room.call(crate::show::add_chart, Kind::Around, chart.clone()).unwrap();
            assert_eq!(out.get("suggestion").is_some(), waits, "{out}");
        }
        for (cells, new) in [("D1 =1", true), ("D1 =SUM(Trips[fare])", false)] {
            let mut room = room(&format!("{TWO}{cells}\n"), json!({}));
            let source = json!({"version": 1, "name": "Trips"});
            room.person(wire::PARTS, "data/trips.json", &source.to_string());
            room.session.sync(&room.doc);
            assert_eq!(is_new(&room.session, &Place::Part("data/trips.json".into())), new);
        }
    }

    #[test]
    fn a_formula_on_a_new_sheet_can_change_at_once_in_review_as_well() {
        for (mode, at_once) in [("direct", true), ("auto", false)] {
            let mut room = room(TWO, json!({"state": "review", "mode": mode}));
            let new = json!({"new_sheets": ["Costs"]});
            assert_eq!(room.at_once("Costs!A2", json!("=1*2"), new), at_once, "{mode}");
            assert_eq!(room.at_once("Costs!A2", json!("=1*3"), json!({})), at_once, "{mode}");
            assert!(!room.at_once("Plan!B1", json!("=A1*3"), json!({})));
        }
    }

    #[test]
    fn an_empty_batch_is_none() {
        let mut args = json!({"version": "a", "batch": " "}).as_object().unwrap().clone();
        let stamp = Stamp { author: ai(), now: String::new(), seed: 0 };
        assert_eq!(Call::read(Kind::Content, &mut args, stamp).unwrap().why.batch, None);
    }

    #[test]
    fn a_format_that_is_only_suggested_gets_no_other_meaning() {
        let book = json!({"version": 1, "sheets": [{"id": "plan"}, {"id": "new"}]});
        let sheets = [("plan", TWO), ("new", "# sheet: New\n")];
        let (doc, session) = open(&files(&sheets, book));
        let mut room = Room { doc, session, seed: 0 };
        let mut look = |at: &str, code: &str| {
            let args = json!({"formats": {"m2": code}, "reason": "Because",
                "cells": [{"range": at, "format": "m2"}]});
            let out = room.call(build::set_style, Kind::Around, args).unwrap();
            out.get("suggestion").is_some()
        };
        assert!(look("Plan!A1", "0.000"));
        assert!(!look("New!A1", "0.000"));
        assert!(look("New!A2", "0.0"));
    }

    #[test]
    fn a_source_that_a_person_agreed_to_does_not_go_at_once() {
        let mut room = room(TWO, json!({}));
        for (confirmed, new) in [(true, false), (false, true)] {
            let source = json!({"version": 1, "name": "Trips", "confirmed": confirmed});
            room.person(wire::PARTS, "data/trips.json", &source.to_string());
            room.session.sync(&room.doc);
            assert_eq!(is_new(&room.session, &Place::Part("data/trips.json".into())), new);
        }
    }

    #[test]
    fn a_new_dashboard_writes_into_no_finished_sheet() {
        let mut room = room(TWO, json!({}));
        let board = |cell: &str| {
            json!({"sheet": "Overview", "reason": "Because", "tiles": [],
                "filters": [{"label": "Only new", "cell": cell, "control": "toggle"}]})
        };
        let out = room.call(crate::show::add_dashboard, Kind::Around, board("Plan!B5")).unwrap();
        assert!(out["suggestion"].is_string(), "{out}");
        assert_eq!(room.session.cells("plan").len(), 2);
    }

    #[test]
    fn only_the_formula_behind_a_name_counts_as_one() {
        let names = json!({"mode": "direct",
            "names": [{"name": "Tax", "ref": "=LAMBDA(x, x*0.2)"}]});
        let mut room = room(TWO, names);
        let name = |more: Value| {
            let mut tax = json!({"name": "Tax"});
            tax.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            json!({"names": [tax], "reason": "Because"})
        };
        let note = name(json!({"note": "From the law"}));
        let out = room.call(build::name_range, Kind::Around, note).unwrap();
        assert!(out.get("suggestion").is_none(), "{out}");
        let other = name(json!({"ref": "=LAMBDA(x, x*0.3)"}));
        let out = room.call(build::name_range, Kind::Around, other).unwrap();
        assert!(out["suggestion"].is_string(), "{out}");
    }

    #[test]
    fn a_dashboard_or_a_chart_is_content() {
        for (path, value) in [
            ("dashboards/plan.json", json!({"version": 1, "tiles": []})),
            ("charts/one.json", json!({"version": 1, "place": {"sheet": "plan"}})),
        ] {
            let mut room = room("# sheet: Plan\n", json!({}));
            assert!(is_new_sheet(&room.session, "plan"));
            room.person(wire::PARTS, path, &value.to_string());
            room.session.sync(&room.doc);
            assert!(!is_new_sheet(&room.session, "plan"), "{path}");
        }
    }

    #[test]
    fn the_workbook_and_the_call_can_say_how_it_lands() {
        let direct = || json!({"mode": "direct"});
        let mut book = room(TWO, json!({}));
        assert!(book.at_once("Plan!A1", json!(2), direct()));
        assert!(!book.at_once("Plan!B1", json!("=A1*3"), direct()), "a formula is changed");
        assert!(!book.at_once("Plan!C1", json!(1), json!({})), "asking once is for once");

        let mut book = room(TWO, json!({"mode": "direct", "state": "review"}));
        assert!(book.at_once("Plan!C1", json!(1), json!({})));
        assert!(!book.at_once("Plan!A1:B1", json!([[1, 2]]), json!({})));
        assert!(!book.at_once("Plan!C2", json!(1), json!({"mode": "suggest"})));

        let mut book = room("# sheet: Plan\n", json!({"mode": "suggest"}));
        assert!(!book.at_once("Plan!A1", json!(1), json!({})));
        let why = book.write("Plan!A1", json!(1), direct()).unwrap_err().0;
        assert!(why.contains("suggestions only"), "{why}");

        let mut book = room("# sheet: Plan\n", json!({"state": "review"}));
        assert!(!book.at_once("Plan!A1", json!(1), json!({})));
        assert!(book.write("Plan!A1", json!(1), direct()).unwrap_err().0.contains("in review"));

        let mut book = room("# sheet: Plan\n", json!({"state": "approved"}));
        assert!(book.write("Plan!A1", json!(1), json!({})).unwrap_err().0.contains("approved"));
        assert!(book.write("Plan!A1", json!(1), json!({"mode": "maybe"})).is_err());
    }

    #[test]
    fn what_shows_on_a_sheet_with_content_waits_as_well() {
        let mut room = room(TWO, json!({}));
        let mut call = |tool: Tool, kind, mut args: Value| {
            args["reason"] = "Clearer".into();
            room.call(tool, kind, args).unwrap().get("suggestion").is_some()
        };
        let new = json!({"blocks": [{"at": "New!A1", "values": 1}], "new_sheets": ["New"]});
        assert!(!call(build::write_range, Kind::Content, new));
        let format = |digits: &str| json!({"cells": [{"range": "New!A1", "format": "money"}], "formats": {"money": digits}});
        assert!(!call(build::set_style, Kind::Around, format("0.00")));
        assert!(call(build::set_style, Kind::Around, format("0")), "it can show on Plan too");
        let dates = json!({"cells": [{"range": "New!A1", "format": "date"}],
            "formats": {"date": "yyyy"}});
        assert!(call(build::set_style, Kind::Around, dates), "every workbook has `date`");
        let chart = |id: &str, cell: &str| {
            json!({"id": id, "type": "bar", "title": "One", "place": {"cell": cell},
                "series": [{"name": "One", "values": "New!A1"}]})
        };
        assert!(!call(crate::show::add_chart, Kind::Around, chart("a", "New!C1")));
        assert!(call(crate::show::add_chart, Kind::Around, chart("b", "Plan!C1")));

        // One that a person puts on Claude's sheet is theirs, and the sheet goes on.
        let table = json!({"version": 1, "name": "T", "ref": "New!A1:A2", "columns": ["1"]});
        assert!(room.at_once("New!B9", json!(1), json!({})));
        room.person(wire::PARTS, "tables/t.json", &table.to_string());
        assert!(room.at_once("New!B9", json!(2), json!({})));
        assert!(!is_new(&room.session, &Place::Part("tables/t.json".into())));
    }

    #[test]
    fn only_a_formula_that_changes_counts_as_one() {
        let mut room = room(TWO, json!({"mode": "direct"}));
        let fill = json!({"from": "Plan!B1", "to": "B1:B4", "reason": "More rows"});
        let out = room.call(build::fill, Kind::Content, fill).unwrap();
        assert!(out.get("suggestion").is_none(), "{out}");
        assert!(room.at_once("Plan!A2:B2", json!([[7, null]]), json!({})));
        assert!(!room.at_once("Plan!A2:B2", json!([[7, 8]]), json!({})));
    }

    #[test]
    fn names_and_styles_follow_the_same_rules() {
        let mut room = room(TWO, json!({"names": [{"name": "Twice", "ref": "Plan!$B$1"}]}));
        let mut name = |name: &str| {
            let args = json!({"reason": "Clearer", "names": [{"name": name, "ref": "Plan!A1"}]});
            room.call(build::name_range, Kind::Around, args).unwrap()
        };
        assert!(name("Start").get("suggestion").is_none(), "a new name");
        assert!(name("Start").get("suggestion").is_none(), "still being built");
        assert!(name("Twice").get("suggestion").is_some());
        let args = json!({"reason": "Clearer", "cells": [{"range": "Plan!A1", "role": "input"}]});
        let out = room.call(build::set_style, Kind::Around, args).unwrap();
        assert_eq!(out["suggested"], json!(["Plan!A1"]));
    }
}
