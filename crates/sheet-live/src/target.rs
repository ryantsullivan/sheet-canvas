//! Finding what a person or Claude means by `Plan!B4:D9`, `Plan`, `B4` or `TotalProfit`.

use sheet_model::address::{MAX_COLS, MAX_ROWS, col_number};
use sheet_model::cells::is_sheet_name;
use sheet_model::reference::is_name;
pub use sheet_model::reference::quoted;
use sheet_model::{CellPos, CellRange};

use crate::session::{Name, Refused, Session};

/// A range on one sheet, by the sheet's id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub sheet: String,
    pub range: CellRange,
}

/// Refuses a name Excel does not allow for a sheet.
pub fn check_sheet_name(name: &str) -> Result<(), Refused> {
    if is_sheet_name(name) {
        return Ok(());
    }
    Err(Refused(format!(
        "`{name}` cannot be a sheet's name. Use 1 to 31 characters, none of : \\ / ? * [ ], and no \
         apostrophe at either end."
    )))
}

/// Refuses a name Excel does not allow for a cell, a range or a formula.
pub fn check_name(name: &str) -> Result<(), Refused> {
    let allowed =
        is_name(name) && !name.eq_ignore_ascii_case("true") && !name.eq_ignore_ascii_case("false");
    if allowed {
        return Ok(());
    }
    Err(Refused(format!(
        "`{name}` cannot be a name. Start with a letter, use letters, digits, dots and underscores, and \
         avoid what reads as a cell address, such as Q1 or FY27."
    )))
}

/// An id for a new sheet or file, made from its name.
pub fn new_id(name: &str, taken: impl Fn(&str) -> bool) -> String {
    let mut id = String::new();
    for c in name.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            id.push(c);
        } else if !id.is_empty() && !id.ends_with('-') {
            id.push('-');
        }
    }
    id.truncate(48);
    let id = id.trim_end_matches('-');
    let id = if id.is_empty() { "sheet" } else { id };
    let numbered = (2..).map(|n| format!("{id}-{n}"));
    std::iter::once(id.to_string())
        .chain(numbered)
        .find(|id| !taken(id) && !sheet_model::book::kept_by_windows(id))
        .expect("ids never run out")
}

/// The sheet with this name, whatever the case, or with this id.
pub fn sheet(session: &Session, name: &str) -> Result<String, Refused> {
    let lower = name.to_lowercase();
    let named = session.order().iter().find(|id| session.sheet_name(id).to_lowercase() == lower);
    if let Some(id) = named.or_else(|| session.order().iter().find(|id| *id == name)) {
        return Ok(id.clone());
    }
    let all: Vec<&str> = session.order().iter().map(|id| session.sheet_name(id)).collect();
    Err(Refused(match all.is_empty() {
        true => format!("There is no sheet `{name}`; the workbook has no sheets yet."),
        false => format!("There is no sheet `{name}`. The sheets are {}.", all.join(", ")),
    }))
}

/// Splits `'It''s'!B4` into its sheet's name, if it has one, and the rest.
pub(crate) fn split(text: &str) -> Option<(Option<String>, &str)> {
    if let Some(rest) = text.strip_prefix('\'') {
        let mut name = String::new();
        let mut chars = rest.char_indices().peekable();
        while let Some((i, c)) = chars.next() {
            if c != '\'' {
                name.push(c);
            } else if chars.next_if(|(_, next)| *next == '\'').is_some() {
                name.push('\'');
            } else {
                let after = &rest[i + 1..];
                return match after.strip_prefix('!') {
                    Some(range) => Some((Some(name), range)),
                    None => after.is_empty().then_some((Some(name), "")),
                };
            }
        }
        return None;
    }
    match text.rsplit_once('!') {
        Some((name, range)) => Some((Some(name.to_string()), range)),
        None => Some((None, text)),
    }
}

/// Reads `B4`, `$B$4:D9`, `B:D` or `4:9`. Whole columns and rows reach the sheet's edge.
pub(crate) fn range(text: &str) -> Option<CellRange> {
    let text = text.replace('$', "").to_ascii_uppercase();
    if let Ok(range) = text.parse() {
        return Some(range);
    }
    let (a, b) = text.split_once(':')?;
    if let (Some(a), Some(b)) = (col_number(a), col_number(b)) {
        return Some(CellRange::new(CellPos::new(1, a), CellPos::new(MAX_ROWS, b)));
    }
    let row = |s: &str| s.parse().ok().filter(|r| (1..=MAX_ROWS).contains(r));
    Some(CellRange::new(CellPos::new(row(a)?, 1), CellPos::new(row(b)?, MAX_COLS)))
}

/// A range written with its sheet, as the files write it. No names.
pub fn plain(session: &Session, text: &str) -> Result<Target, Refused> {
    let (name, rest) = split(text.trim())
        .ok_or_else(|| Refused(format!("`{text}` has a quote that is not closed.")))?;
    let found = range(rest).ok_or_else(|| {
        Refused(format!("`{text}` is not a range. Write it with its sheet, such as Plan!B4:D9."))
    })?;
    let sheet = match name {
        Some(name) => sheet(session, &name)?,
        None => match session.order() {
            [only] => only.clone(),
            _ => {
                return Err(Refused(format!(
                    "`{text}` needs its sheet, such as Plan!{rest}, because the workbook has several."
                )));
            }
        },
    };
    Ok(Target { sheet, range: found })
}

/// The defined name a text means. One for the whole workbook comes first; `Plan!Total` is the one for
/// that sheet.
pub(crate) fn named(session: &Session, text: &str) -> Result<Option<Name>, Refused> {
    let (on, name) = match split(text) {
        Some((Some(on), name)) if !name.is_empty() => (sheet(session, &on).ok(), name),
        _ => (None, text),
    };
    let lower = name.to_lowercase();
    // One left over from a sheet that is gone means nothing.
    let here = |n: &Name| n.sheet.as_ref().is_none_or(|id| session.order().contains(id));
    let mut found: Vec<Name> = session.names();
    found.retain(|n| n.name.to_lowercase() == lower && here(n));
    if on.is_some() {
        found.retain(|n| n.sheet == on || n.sheet.is_none());
        found.sort_by_key(|n| n.sheet.is_none());
    } else if name != text {
        return Ok(None);
    } else {
        found.sort_by_key(|n| n.sheet.is_some());
        if let [first, second, ..] = &found[..]
            && first.sheet.is_some()
        {
            let on = |n: &Name| {
                let id = n.sheet.clone().unwrap_or_default();
                format!("{}!{name}", quoted(session.sheet_name(&id)))
            };
            return Err(Refused(format!(
                "Several sheets have their own `{name}`. Say which, such as {} or {}.",
                on(first),
                on(second)
            )));
        }
    }
    Ok(found.into_iter().next())
}

/// What a text means, where a range that names no sheet is on this one.
pub fn resolve_on(session: &Session, sheet: &str, text: &str) -> Result<Target, Refused> {
    match split(text).and_then(|(on, rest)| Some((on, range(rest)?))) {
        Some((None, range)) => Ok(Target { sheet: sheet.to_string(), range }),
        _ => resolve(session, text),
    }
}

/// Why the cells of a linked source or a pivot cannot stand for it, when it has no table.
pub(crate) fn no_table(session: &Session, name: &str) -> Option<Refused> {
    let block = session.blocks().iter().find(|b| b.name.to_lowercase() == name.to_lowercase())?;
    let name = &block.name;
    if let Some((_, why)) = &block.problem {
        return Some(Refused(format!("{name} has no result: {why}.")));
    }
    block.cut_from.map(|rows| {
        Refused(format!(
            "{name} shows only the first of its {rows} rows, so its cells cannot stand for it. Use a \
             pivot over it, which reads them all."
        ))
    })
}

/// What a text means: a range, a whole sheet by its name, a defined name or a table.
pub fn resolve(session: &Session, text: &str) -> Result<Target, Refused> {
    let text = text.trim();
    let is_range = split(text).is_some_and(|(_, rest)| range(rest).is_some());
    if is_range {
        return plain(session, text);
    }
    let lower = text.to_lowercase();
    if let Some(name) = named(session, text)? {
        let refers = name.refers.strip_prefix('=').unwrap_or(&name.refers);
        return plain(session, refers).map_err(|_| {
            Refused(format!("{} is the formula {}, not a range of cells.", name.name, name.refers))
        });
    }
    if let Some(table) = session.named_tables().into_iter().find(|t| t.name.to_lowercase() == lower)
    {
        return Ok(table.at);
    }
    if let Some(why) = no_table(session, &lower) {
        return Err(why);
    }
    let named = match split(text) {
        Some((Some(name), "")) => name,
        _ => text.to_string(),
    };
    if let Ok(sheet) = sheet(session, &named) {
        let used = session.used(&sheet);
        let range = used.map_or(CellRange::cell(CellPos::new(1, 1)), |used| {
            CellRange::new(CellPos::new(1, 1), used.end)
        });
        return Ok(Target { sheet, range });
    }
    let sheets: Vec<&str> = session.order().iter().map(|id| session.sheet_name(id)).collect();
    Err(Refused(format!(
        "`{text}` is not a range, a name, a table or a sheet of this workbook. The sheets are {}.",
        sheets.join(", ")
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::tests::{files, open};
    use serde_json::json;

    #[test]
    fn ranges_names_and_sheets_are_found() {
        let (_, session) = open(&files(
            &[("plan", "# sheet: Plan\nB2 1\nC9 2\n"), ("costs", "# sheet: Bob's costs\n")],
            json!({"sheets": [{"id": "plan"}, {"id": "costs"}], "names": [
                {"name": "Total", "ref": "Plan!$C$9"}, {"name": "Rate", "ref": "=1+Plan!$B$2"}]}),
        ));
        let found = |text: &str| {
            resolve(&session, text).map(|t| session.address(&t.sheet, t.range)).map_err(|e| e.0)
        };
        for (text, address) in [
            ("Plan!b2:$C$4", "Plan!B2:C4"),
            ("plan!C4:B2", "Plan!B2:C4"),
            ("'Bob''s costs'!A1", "'Bob''s costs'!A1"),
            ("Bob's costs!A1", "'Bob''s costs'!A1"),
            ("Plan!B:C", "Plan!B1:C1048576"),
            ("Plan!2:3", "Plan!A2:XFD3"),
            ("total", "Plan!C9"),
            ("Plan", "Plan!A1:C9"),
            ("'Bob''s costs'", "'Bob''s costs'!A1"),
        ] {
            assert_eq!(found(text).as_deref(), Ok(address), "{text}");
        }
        for (text, why) in [
            ("A1", "needs its sheet"),
            ("Costs!A1", "There is no sheet"),
            ("Rate", "is the formula"),
            ("Profit", "is not a range"),
        ] {
            assert!(found(text).unwrap_err().contains(why), "{text}");
        }
    }

    #[test]
    fn names_follow_excels_rules() {
        for good in ["TotalProfit", "_x", "Rate.2027", "RCX", "Tax_1"] {
            assert!(check_name(good).is_ok(), "{good}");
        }
        for bad in ["Q1", "fy27", "R1C1", "r", "C", "R2", "2x", "a b", "TRUE", "", "a-b", "Größe"]
        {
            assert!(check_name(bad).is_err(), "{bad}");
        }
        assert_eq!(
            ["Plan", "Q1", "Unit costs", "Bob's", "2027", "R1"].map(quoted),
            ["Plan", "'Q1'", "'Unit costs'", "'Bob''s'", "'2027'", "'R1'"]
        );
        assert_eq!(new_id("Unit costs (2027)", |id| id == "unit-costs-2027"), "unit-costs-2027-2");
        assert_eq!(new_id("数字", |_| false), "sheet");
        assert_eq!(new_id("Aux", |_| false), "aux-2");
        assert_eq!(new_id("COM1", |_| false), "com1-2");
        assert_eq!(new_id("Com", |_| false), "com");
    }

    #[test]
    fn a_name_on_several_sheets_is_never_guessed() {
        let named = |names: serde_json::Value| {
            open(&files(
                &[("plan", "# sheet: Plan\n"), ("costs", "# sheet: Costs\n")],
                json!({"sheets": [{"id": "plan"}, {"id": "costs"}], "names": names}),
            ))
            .1
        };
        let found = |session: &Session, text: &str| {
            resolve(session, text).map(|t| session.address(&t.sheet, t.range)).map_err(|e| e.0)
        };
        let on = |sheet: &str, at: &str| json!({"name": "Total", "ref": at, "sheet": sheet});
        let session = named(json!([on("costs", "Costs!A1"), {"name": "Total", "ref": "Plan!B2"}]));
        assert_eq!(found(&session, "Total").as_deref(), Ok("Plan!B2"));
        assert_eq!(found(&session, "costs!total").as_deref(), Ok("Costs!A1"));
        assert_eq!(found(&session, "Plan!Total").as_deref(), Ok("Plan!B2"));
        let session = named(json!([on("costs", "Costs!A1"), on("gone", "B2")]));
        assert_eq!(found(&session, "Total").as_deref(), Ok("Costs!A1"));
        let session = named(json!([on("costs", "Costs!A1"), on("plan", "Plan!A1")]));
        assert!(found(&session, "Total").unwrap_err().contains("Costs!Total"));
    }
}
