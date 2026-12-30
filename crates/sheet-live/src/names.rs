//! The names a person gives cells and formulas: to list them, make them, change them and take them away.

use serde_json::{Value, json};
use sheet_model::formula::{self, rename_on_sheet, rename_table};
use sheet_model::reference::quoted;

use crate::build::fixed;
use crate::follow::How;
use crate::page::rewrite_all;
use crate::session::{Draft, Refused, Session};
use crate::tables::is_taken;
use crate::target;

/// The names of a workbook as the page lists them, in the order of the alphabet.
pub(crate) fn listed(session: &Session) -> Vec<Value> {
    let mut names = session.names();
    names.sort_by_cached_key(|name| name.name.to_lowercase());
    let one = |name: crate::session::Name| {
        let refers = name.refers.strip_prefix('=').unwrap_or(&name.refers);
        let at = target::plain(session, refers).ok();
        let shown = match &at {
            Some(at) => session.address(&at.sheet, at.range),
            None => format!("={refers}"),
        };
        let only = name.sheet.as_deref();
        json!({
            "name": name.name,
            "refersTo": shown,
            "sheet": at.map(|at| at.sheet),
            "note": name.note,
            "only": only.map(|id| session.sheet_name(id)),
            "scope": only,
        })
    };
    names.into_iter().map(one).collect()
}

/// What typed text stands for in a name: cells with their sheet, held in place, or a formula.
fn refers(session: &Session, text: &str) -> Result<String, Refused> {
    let text = text.trim();
    let Some(inner) = text.strip_prefix('=') else {
        return Ok(fixed(session, &target::resolve(session, text)?));
    };
    if let Ok(at) = target::plain(session, inner) {
        return Ok(fixed(session, &at));
    }
    if let Err(why) = sheet_trace::parse(inner) {
        return Err(Refused(format!("The formula does not read: {why}")));
    }
    formula::pinned(text).ok_or_else(|| {
        Refused("Write each reference with its sheet, such as Inputs!B2, as a name is used from everywhere.".into())
    })
}

/// Makes a name, or changes the one that `was` is, which belongs to one sheet with a `scope`. Without `name` it goes, and the formulas that read it
/// read what it stood for.
pub(crate) fn edit(
    draft: &mut Draft,
    (was, scope): (Option<&str>, Option<&str>),
    name: Option<&str>,
    to: Option<&str>,
) -> Result<(), Refused> {
    let mut all = match draft.book.get("names") {
        Some(Value::Array(list)) => list.clone(),
        _ => Vec::new(),
    };
    let same = |entry: &Value, name: &str| {
        let own = entry.get("name").and_then(Value::as_str);
        own.is_some_and(|own| own.to_lowercase() == name.to_lowercase())
    };
    let to = to.map(|text| refers(draft.session(), text)).transpose()?;
    let Some(was) = was else {
        let (Some(name), Some(to)) = (name.map(str::trim), to) else {
            return Err(Refused("A name needs the cells that it is for.".into()));
        };
        free(draft.session(), name)?;
        all.push(json!({ "name": name, "ref": to }));
        draft.book.insert("names".into(), all.into());
        return Ok(());
    };
    let of = |entry: &Value| entry.get("sheet").and_then(Value::as_str).map(str::to_string);
    let is_it = |entry: &Value| same(entry, was) && of(entry).as_deref() == scope;
    let Some(at) = all.iter().position(is_it) else {
        return Err(Refused(format!("There is no name `{was}` any more.")));
    };
    let own = all[at]["name"].as_str().unwrap_or_default().to_string();
    let only = of(&all[at]);
    // Sheets with a name of their own that reads the same mean that one.
    let others: Vec<String> = all.iter().filter(|entry| same(entry, was)).filter_map(of).collect();
    let stood = all[at]["ref"].as_str().unwrap_or("#REF!").to_string();
    // A name of one sheet means nothing on the others.
    let on = |sheet: Option<&str>| match &only {
        Some(only) => sheet == Some(only),
        None => sheet.is_none_or(|sheet| !others.iter().any(|other| other == sheet)),
    };
    let instead = match name.map(str::trim) {
        Some(name) if name == own => None,
        Some(name) => {
            // The same name in other letters is still its own.
            if name.to_lowercase() != own.to_lowercase() {
                free(draft.session(), name)?;
            }
            all[at]["name"] = name.into();
            Some(name.to_string())
        }
        None => {
            all.remove(at);
            Some(match stood.strip_prefix('=') {
                Some(formula) => format!("({formula})"),
                None => stood,
            })
        }
    };
    if let (Some(to), Some(_)) = (to, name) {
        all[at]["ref"] = to.into();
    }
    draft.book.insert("names".into(), all.into());
    let Some(instead) = instead else { return Ok(()) };
    // Open suggestions still have the old name.
    draft.moved = true;
    // Other sheets read it with its own in front.
    let from = only.as_ref().map(|id| draft.session().sheet_name(id).to_string());
    let there = match (&from, name) {
        (Some(from), Some(_)) => format!("{}!{instead}", quoted(from)),
        _ => instead.clone(),
    };
    rewrite_all(draft, How::Sheets, |sheet, formula| {
        let formula = match on(sheet) {
            true => rename_table(formula, &own, &instead),
            false => formula.to_string(),
        };
        match &from {
            Some(from) => rename_on_sheet(&formula, from, &own, &there),
            None => formula,
        }
    });
    let Some(Value::Array(watched)) = draft.book.get_mut("watched") else { return Ok(()) };
    let is_it = |item: &Value| {
        let text = item.as_str().unwrap_or_default().to_lowercase();
        only.is_none() && text == own.to_lowercase()
    };
    match name {
        Some(_) => watched.iter_mut().filter(|item| is_it(item)).for_each(|item| {
            *item = instead.as_str().into();
        }),
        // Cells can be watched by their address too, but a formula cannot.
        None => watched.retain_mut(|item| {
            if !is_it(item) {
                return true;
            }
            *item = instead.as_str().into();
            !instead.starts_with('(')
        }),
    }
    Ok(())
}

fn free(session: &Session, name: &str) -> Result<(), Refused> {
    target::check_name(name)?;
    match is_taken(session, name) {
        Some("cells") => Err(Refused(format!("`{name}` is a name already. Names has the list."))),
        Some(what) => Err(Refused(format!("`{name}` is already the name of {what}."))),
        None => Ok(()),
    }
}
