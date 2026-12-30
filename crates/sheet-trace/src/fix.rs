//! What to do about an error, beside [`cause`](crate::cause), which says why it is there.

use std::ops::Range;

use serde::Serialize;
use sheet_model::calc::CellRef;
use sheet_model::cells::Content;
use sheet_model::functions::{self, is_function};
use sheet_model::{CellValue, ErrorCode, Spark};

use crate::cause::{self, culprit, divisor, lookup};
use crate::graph::{Formula, whole};
use crate::model::Model;
use crate::parse::{Expr, Kind, parse};

/// How to get rid of an error, in a sentence or two, and the formula that would when that is known.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Fix {
    pub how: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instead: Option<Instead>,
}

/// A formula put right.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Instead {
    /// The name that is meant, such as `SUM`, or what else changes.
    pub name: String,
    pub formula: String,
}

/// How to fix the error in the cell where it began. None where there is nothing to do, or where the
/// reason already says it.
pub(crate) fn fix(model: &Model, at: CellRef) -> Option<Fix> {
    let code = cause::error(model, at)?;
    if model.result(at).is_some() {
        return None;
    }
    let Some(formula) = model.graph.formula(at) else {
        return match model.line(at).map(|line| &line.content) {
            _ if code == ErrorCode::Unreadable => {
                say("Type it again, or correct the line in the file.")
            }
            Some(Content::Error(_)) => say("Type a value or a formula over it."),
            _ => None,
        };
    };
    if formula.problem.is_some() {
        return commas(&formula.text);
    }
    let expr = parse(&formula.text).ok()?;
    let address = |cell| model.graph.cell_address(cell);
    if let (ErrorCode::Name | ErrorCode::Ref, Some(gone)) = (code, missing_column(model, at, &expr))
    {
        return match nearest(&gone.column, gone.columns.iter().map(String::as_str)) {
            Some(name) => did_you_mean(formula, &gone.column, gone.from, name),
            None => say(format!("Its columns are {}.", listed(&gone.columns))),
        };
    }
    match code {
        ErrorCode::Name | ErrorCode::Ref if !formula.unknown.is_empty() => {
            misnamed(model, at, formula, &expr)
        }
        ErrorCode::Name => misspelled(model, formula, &expr),
        ErrorCode::Ref if !names_gone(&expr) => {
            say("Check the numbers that say which row or column it takes, and how far it reaches.")
        }
        ErrorCode::Ref => {
            say("Undo brings deleted cells back. You can also put the right cells in the formula.")
        }
        ErrorCode::Div0 => match divisor(model, &expr, at) {
            Some(by) if model.is_blank(by) => say(format!("Type a number in {}.", address(by))),
            Some(by) => say(format!(
                "Check the value in {}. If 0 is right there, IFERROR can show something else instead.",
                address(by)
            )),
            None => say("Check that the cells it counts or averages hold numbers and not text."),
        },
        ErrorCode::Value if matches!(Spark::read(&formula.text), Some(Err(_))) => None,
        ErrorCode::Value => match culprit(model, &expr, at) {
            Some(cell) => {
                let CellValue::Text(text) = model.value(cell) else { return None };
                let address = address(cell);
                say(match text.trim().starts_with(|c: char| c.is_ascii_digit()) {
                    true => format!(
                        "Type only the number in {address}, and put the rest in its header or number format."
                    ),
                    false => {
                        format!("Type a number in {address}, or add up with SUM, which skips text.")
                    }
                })
            }
            None => say("Check that each cell and argument it uses is of the kind it needs."),
        },
        ErrorCode::NotAvailable => match lookup(model, &expr, at) {
            Some(_) => say(
                "Check the spelling and any spaces around it. IFNA can show something else when nothing is found.",
            ),
            None if says_none(&expr) => say("Take NA() out of the formula to show something else."),
            None => {
                say("Check what it looks for. IFNA can show something else when nothing is found.")
            }
        },
        ErrorCode::Num => say(
            "Check the numbers it is given, such as a negative one where only positive ones work.",
        ),
        ErrorCode::Spill => say(
            "Empty the cells below and to the right of it, or move the formula to where there is room.",
        ),
        ErrorCode::Circular => {
            let own =
                formula.reads.iter().any(|read| !read.place_only && holds(read.range, whole(at)));
            say(match own {
                true => format!("Take {} itself out of the cells it reads.", address(at)),
                false => "Change this formula, or one of those it reads, so that they don't go around in a circle.".into(),
            })
        }
        ErrorCode::Unsupported => {
            say("Use another function, or ask the AI for a formula that does the same.")
        }
        _ => None,
    }
}

/// Where decimals have a comma, a `;` stands between arguments. Here that is a comma, and decimals have a
/// point.
fn commas(text: &str) -> Option<Fix> {
    let mut formula = String::new();
    let mut quote = None;
    let mut depth = 0u32;
    let mut before = ' ';
    let mut rest = text.chars().peekable();
    while let Some(c) = rest.next() {
        let is_digit = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());
        let new = match (quote, c) {
            (Some(open), _) => {
                quote = (c != open).then_some(open);
                c
            }
            (None, '"' | '\'') => {
                quote = Some(c);
                c
            }
            (None, ';') if depth == 0 => ',',
            (None, ',') if is_digit(Some(before)) && is_digit(rest.peek().copied()) => '.',
            _ => c,
        };
        if quote.is_none() {
            depth = match c {
                '{' => depth + 1,
                '}' => depth.saturating_sub(1),
                _ => depth,
            };
        }
        before = c;
        formula.push(new);
    }
    if !formula.contains(',') || formula == text || !text.contains(';') || parse(&formula).is_err()
    {
        return None;
    }
    let how = "Put a comma between arguments, and a point before decimals.".into();
    Some(Fix { how, instead: Some(Instead { name: "commas".into(), formula }) })
}

fn holds(range: sheet_model::calc::RangeRef, cell: sheet_model::calc::RangeRef) -> bool {
    range.sheet == cell.sheet && range.range.overlaps(&cell.range)
}

/// Whether `#REF!` stands in the formula, where cells it read were deleted.
fn names_gone(expr: &Expr) -> bool {
    let mut found = false;
    expr.each(&mut |part| found |= matches!(part.kind, Kind::Error(ErrorCode::Ref)));
    found
}

/// A few names, and how many more there are.
fn listed(names: &[String]) -> String {
    const MOST: usize = 8;
    let some = names.iter().take(MOST).cloned().collect::<Vec<_>>().join(", ");
    match names.len().saturating_sub(MOST) {
        0 => some,
        more => format!("{some} and {more} more"),
    }
}

/// A column that a table does not have.
pub(crate) struct Gone {
    pub table: String,
    pub column: String,
    columns: Vec<String>,
    /// Where the column stands in the formula, or its end when that is not clear.
    from: usize,
}

pub(crate) fn missing_column(model: &Model, at: CellRef, expr: &Expr) -> Option<Gone> {
    let text = &model.graph.formula(at)?.text;
    let mut found = None;
    expr.each(&mut |part| {
        let Kind::Table(table) = &part.kind else { return };
        let Some((name, columns, column)) = model.graph.missing_column(table, at) else { return };
        found.get_or_insert_with(|| Gone {
            table: name.to_string(),
            column: column.to_string(),
            columns: columns.to_vec(),
            from: column_in(text, part.span.clone(), column).unwrap_or(text.len()),
        });
    });
    found
}

/// Where a column stands in a reference to a table: whole between its brackets, as others can begin
/// with the same letters.
fn column_in(text: &str, span: Range<usize>, column: &str) -> Option<usize> {
    let part = text.get(span.clone())?;
    let mut places = part.match_indices(column).map(|(at, _)| at);
    let at = places.find(|at| {
        part[..*at].ends_with(['[', '@']) && part[at + column.len()..].starts_with(']')
    })?;
    Some(span.start + at)
}

fn says_none(expr: &Expr) -> bool {
    let mut found = false;
    expr.each(&mut |part| found |= matches!(&part.kind, Kind::Call { name, .. } if name == "NA"));
    found
}

fn say(how: impl Into<String>) -> Option<Fix> {
    Some(Fix { how: how.into(), instead: None })
}

/// The first function of a formula that neither Excel nor the workbook has, and where it stands.
pub(crate) fn no_such_function(model: &Model, expr: &Expr) -> Option<(String, usize)> {
    let names = &model.book.workbook.names;
    let mut found = None;
    expr.each_free(&mut |part| {
        let Kind::Call { name, .. } = &part.kind else { return };
        let known = is_function(name) || names.iter().any(|n| n.name.eq_ignore_ascii_case(name));
        if !known && found.is_none() {
            found = Some((name.clone(), part.span.start));
        }
    });
    found
}

fn misspelled(model: &Model, formula: &Formula, expr: &Expr) -> Option<Fix> {
    let Some((wrong, from)) = no_such_function(model, expr) else {
        return say("Check the spelling of the names in it.");
    };
    if wrong == "SPARKLINE" {
        return say("Put SPARKLINE in a cell of its own.");
    }
    let meant = ALIASES.iter().find(|(other, _)| *other == wrong).map(|(_, name)| *name);
    let own = model.book.workbook.names.iter().map(|name| name.name.as_str());
    let meant = meant
        .or_else(|| nearest(&wrong, functions::everyday().chain(functions::all())))
        .or_else(|| nearest(&wrong, own));
    match meant {
        Some(name) => did_you_mean(formula, &wrong, from, name),
        None => say(
            "Check its spelling. Typing the first letters in the formula lists the functions there are.",
        ),
    }
}

/// For a name, a table or a sheet that the workbook does not have.
fn misnamed(model: &Model, at: CellRef, formula: &Formula, expr: &Expr) -> Option<Fix> {
    let wrong = &formula.unknown[0];
    if cause::let_down(model, wrong).is_some() {
        return None;
    }
    if wrong.starts_with('[') {
        return say(
            "Formulas can't read other files. Link the file or copy the values here first.",
        );
    }
    let mut place = None;
    let mut is_sheet = false;
    expr.each_free(&mut |part| {
        let found = match &part.kind {
            Kind::Name { sheets: None, name } => name.eq_ignore_ascii_case(wrong),
            Kind::Table(table) => {
                table.table.as_ref().is_some_and(|t| t.eq_ignore_ascii_case(wrong))
            }
            Kind::Name { sheets: Some(sheets), .. } => {
                is_sheet |= sheets.first.eq_ignore_ascii_case(wrong);
                false
            }
            Kind::Area(area) => {
                is_sheet |=
                    area.sheets.as_ref().is_some_and(|s| s.first.eq_ignore_ascii_case(wrong));
                false
            }
            _ => false,
        };
        if found && place.is_none() {
            place = Some(part.span.start);
        }
    });
    if is_sheet {
        return match nearest(wrong, model.graph.sheets().iter().map(String::as_str)) {
            Some(name) => say(format!("Did you mean the sheet {name}?")),
            None => say("Check the name of the sheet. It may have been renamed or deleted."),
        };
    }
    let here = model.sheet_id(at.sheet);
    let names = model.book.workbook.names.iter();
    let names = names.filter(|name| name.sheet.as_deref().is_none_or(|sheet| sheet == here));
    let tables = model.book.tables.values().map(|table| table.name.as_str());
    let filled = model.results().iter().map(|filled| filled.name.as_str());
    let known = names.map(|name| name.name.as_str()).chain(tables).chain(filled);
    match (nearest(wrong, known), place) {
        (Some(name), Some(from)) => did_you_mean(formula, wrong, from, name),
        (Some(name), None) => say(format!("Did you mean {name}?")),
        (None, _) => say(format!(
            "Check its spelling. If it is meant as text, put it in quotes: \"{wrong}\"."
        )),
    }
}

fn did_you_mean(formula: &Formula, wrong: &str, from: usize, name: &str) -> Option<Fix> {
    let how = format!("Did you mean {name}?");
    let there = formula.text.get(from..from + wrong.len());
    // A name in quotes, or one with a prefix, stands there in another way.
    let instead = there.filter(|there| there.eq_ignore_ascii_case(wrong)).map(|_| Instead {
        name: name.to_string(),
        formula: format!("{}{name}{}", &formula.text[..from], &formula.text[from + wrong.len()..]),
    });
    Some(Fix { how, instead })
}

/// What functions are called elsewhere, or in short.
const ALIASES: [(&str, &str); 16] = [
    ("ADD", "SUM"),
    ("AVG", "AVERAGE"),
    ("CEIL", "CEILING"),
    ("IFNULL", "IFNA"),
    ("LCASE", "LOWER"),
    ("LENGTH", "LEN"),
    ("MAXIMUM", "MAX"),
    ("MEAN", "AVERAGE"),
    ("MINIMUM", "MIN"),
    ("MULTIPLY", "PRODUCT"),
    ("POW", "POWER"),
    ("STDDEV", "STDEV.S"),
    ("SUBSTR", "MID"),
    ("SUBSTRING", "MID"),
    ("TOTAL", "SUM"),
    ("UCASE", "UPPER"),
];

/// The name closest to a misspelled one, the first of equals. None when all are too far off to be
/// what was meant.
fn nearest<'a>(wrong: &str, names: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let wrong: Vec<char> = wrong.to_uppercase().chars().collect();
    let most = match wrong.len() {
        0..=2 => return None,
        3..=5 => 1,
        _ => 2,
    };
    let far = |name: &str| typos(&wrong, &name.to_uppercase().chars().collect::<Vec<_>>());
    let near = names.map(|name| (far(name), name)).filter(|(far, _)| (1..=most).contains(far));
    near.min_by_key(|(far, _)| *far).map(|(_, name)| name)
}

/// How many letters were left out, added, mistaken or swapped with the next one.
fn typos(a: &[char], b: &[char]) -> usize {
    if a.len().abs_diff(b.len()) > 2 {
        return usize::MAX;
    }
    let mut before = vec![0; b.len() + 1];
    let mut last: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut row = vec![i; b.len() + 1];
        for j in 1..=b.len() {
            let same = usize::from(a[i - 1] != b[j - 1]);
            row[j] = (last[j - 1] + same).min(last[j] + 1).min(row[j - 1] + 1);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                row[j] = row[j].min(before[j - 2] + 1);
            }
        }
        before = std::mem::replace(&mut last, row);
    }
    last[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{at, book};
    use sheet_kit::SheetKit;

    /// What is said of a cell that shows `code`, with the cells beside it as `typed` gives them.
    fn of(formula: &str, code: ErrorCode, typed: &[(&str, CellValue)]) -> (String, Fix) {
        let rows = format!("A1   {formula}\nB1   \"x\"\nB2   =C1");
        let names = [("Rate", "Plan!$C$9"), ("Twice", "=LAMBDA(x,2*x)")];
        let book = book(&[("Plan", &rows), ("Costs", "A1   5")], &names);
        let kit = SheetKit::neutral();
        let model = Model::new(&book, &kit, |cell| {
            let name = cell.cell.to_string();
            match typed.iter().find(|(at, _)| cell.sheet == 0 && *at == name) {
                Some((_, value)) => value.clone(),
                None if name == "A1" && cell.sheet == 0 => CellValue::Error { error: code },
                None => CellValue::Blank,
            }
        });
        let error = crate::explain(&model, at(&model, "Plan!A1")).error.unwrap();
        (error.why, error.fix.unwrap())
    }

    #[test]
    fn semicolons_become_commas() {
        let new = |formula: &str| commas(formula).map(|fix| fix.instead.unwrap().formula);
        assert_eq!(new("=SUM(B1;B2)").as_deref(), Some("=SUM(B1,B2)"));
        assert_eq!(new("=ROUND(A1*1,5;2)").as_deref(), Some("=ROUND(A1*1.5,2)"));
        assert_eq!(new("=IF(A1=\"a;b\";1;2)").as_deref(), Some("=IF(A1=\"a;b\",1,2)"));
        assert_eq!(new("=SUM(B1,B2"), None);
    }

    #[test]
    fn a_misspelled_name_is_put_right_in_the_formula() {
        for (formula, why, how, instead) in [
            (
                "=1+SUMM(B1:B2)",
                "There is no function called SUMM.",
                "Did you mean SUM?",
                Some("=1+SUM(B1:B2)"),
            ),
            (
                "=avg(B1)",
                "There is no function called AVG.",
                "Did you mean AVERAGE?",
                Some("=AVERAGE(B1)"),
            ),
            (
                "=Twise(B1)",
                "There is no function called TWISE.",
                "Did you mean Twice?",
                Some("=Twice(B1)"),
            ),
            (
                "=B1*Raet",
                "Nothing in this workbook is called Raet.",
                "Did you mean Rate?",
                Some("=B1*Rate"),
            ),
            (
                "=IF(B1=Yes,1,2)",
                "Nothing in this workbook is called Yes.",
                "Check its spelling. If it is meant as text, put it in quotes: \"Yes\".",
                None,
            ),
            (
                "=Cost!A1",
                "Nothing in this workbook is called Cost.",
                "Did you mean the sheet Costs?",
                None,
            ),
        ] {
            let (said, fix) = of(formula, ErrorCode::Name, &[]);
            assert_eq!((&said[..], &fix.how[..]), (why, how), "{formula}");
            assert_eq!(fix.instead.map(|i| i.formula).as_deref(), instead, "{formula}");
        }
    }

    #[test]
    fn a_column_is_told_from_its_table() {
        let mut book = crate::testing::bike_share();
        let sheet = book.sheet_order()[0].to_string();
        let mut say = |formula: &str| {
            let cells = &mut book.sheets.get_mut(&sheet).unwrap().cells.cells;
            let line = sheet_model::cells::CellLine::new(Content::Formula(formula.into()));
            cells.insert("Z1".parse().unwrap(), line);
            let kit = SheetKit::neutral();
            let error = CellValue::Error { error: ErrorCode::Ref };
            let model = Model::new(&book, &kit, |at| match at.cell.col {
                26 => error.clone(),
                _ => CellValue::Blank,
            });
            let at = CellRef { sheet: 0, cell: "Z1".parse().unwrap() };
            let error = crate::explain(&model, at).error.unwrap();
            (error.why, error.fix.unwrap())
        };
        let (why, fix) = say("=SUM(Stations[Bkes])");
        assert_eq!(why, "The table Stations has no column called Bkes.");
        assert_eq!(fix.instead.unwrap().formula, "=SUM(Stations[Bikes])");
        for (wrong, right) in [
            ("=SUM(Stations[[Bikes]:[Bike]])", "=SUM(Stations[[Bikes]:[Bikes]])"),
            ("=SUM(Stations[[#Totals],[Bike]])", "=SUM(Stations[[#Totals],[Bikes]])"),
            ("=SUM(Stations[@Bike])", "=SUM(Stations[@Bikes])"),
        ] {
            assert_eq!(say(wrong).1.instead.unwrap().formula, right);
        }
        let (_, fix) = say("=SUM(Stations[Weather])");
        assert!(fix.how.starts_with("Its columns are "), "{}", fix.how);
        let (_, fix) = say("=INDEX(A1:A3,9)");
        assert!(fix.how.starts_with("Check the numbers"), "{}", fix.how);
    }

    #[test]
    fn the_cell_to_look_at_is_named() {
        let text = |text: &str| CellValue::Text(text.into());
        for (formula, code, typed, says) in [
            ("=B1/C1", ErrorCode::Div0, vec![], "Type a number in Plan!C1."),
            (
                "=B1/C1",
                ErrorCode::Div0,
                vec![("C1", CellValue::Number(0.0))],
                "Check the value in Plan!C1.",
            ),
            (
                "=B1+1",
                ErrorCode::Value,
                vec![("B1", text("12 kg"))],
                "Type only the number in Plan!B1",
            ),
            ("=B1+1", ErrorCode::Value, vec![("B1", text("n/a"))], "Type a number in Plan!B1"),
            (
                "=VLOOKUP(B1,D1:E9,2,FALSE)",
                ErrorCode::NotAvailable,
                vec![("B1", text("Nroth"))],
                "Check the spelling",
            ),
            ("=SUM(A1:A3)", ErrorCode::Circular, vec![], "Take Plan!A1 itself out"),
            ("=B2+1", ErrorCode::Circular, vec![], "Change this formula"),
            ("=NA()", ErrorCode::NotAvailable, vec![], "Take NA() out"),
        ] {
            let (_, fix) = of(formula, code, &typed);
            assert!(fix.how.starts_with(says), "{formula}: {}", fix.how);
        }
        let (why, _) =
            of("=VLOOKUP(B1,D1:E9,2,FALSE)", ErrorCode::NotAvailable, &[("B1", text("Nroth"))]);
        assert!(why.starts_with("It looks for \"Nroth\", from Plan!B1"), "{why}");
        // Something else in the formula can miss too.
        let (why, _) = of(
            "=MATCH(B1,D1:D9)+MATCH(B2,D1:D9)",
            ErrorCode::NotAvailable,
            &[("B1", text("Nroth"))],
        );
        assert_eq!(why, "It looks for something that is not there.");
    }

    #[test]
    fn the_nearest_name_is_what_was_meant() {
        for (wrong, meant) in [
            ("SUMM", Some("SUM")),
            ("AVERGE", Some("AVERAGE")),
            ("VLOKUP", Some("VLOOKUP")),
            ("CUONT", Some("COUNT")),
            ("CONUTIF", Some("COUNTIF")),
            ("MARGINCALC", None),
            ("QX", None),
        ] {
            let names = functions::everyday().chain(functions::all());
            assert_eq!(nearest(wrong, names), meant, "{wrong}");
        }
        assert_eq!(nearest("rate", ["Rate"].into_iter()), None);
    }
}
