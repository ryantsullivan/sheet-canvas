//! Works out the formulas of conditional formats, in a calculation of its own beside the workbook's.
//! It holds the values that the workbook's cells show and mostly none of their formulas, so asking for more
//! cells is quick, and nothing that happens there reaches the workbook.

use std::collections::{BTreeMap, HashSet};

use sheet_model::calc::{CalcBook, CalcEngine, CalcName, CalcSheet, CellEdit, CellInput, CellRef};
use sheet_model::{CellPos, CellRange, CellValue, formula};
use sheet_trace::parse::{Expr, Kind};

use crate::marks::Probe;
use crate::session::Session;

/// What asks how a cell gets its value. A rule that does needs the workbook's formulas.
const ASKING: [&str; 4] = ["ISFORMULA", "FORMULATEXT", "SUBTOTAL", "AGGREGATE"];

/// With more results than this, the next change starts afresh with the ones in sight.
const MOST: usize = 20_000;

/// Each formula has a sheet of its own after the workbook's. A cell there holds what the formula comes
/// to for the cell in the same place.
#[derive(Default)]
pub struct Aside {
    /// None when it failed. It is tried again after the next change.
    calc: Option<Box<dyn CalcEngine>>,
    known: HashSet<CellRef>,
    /// The formulas as they are given to it, by the place of the rule.
    formulas: Vec<Option<String>>,
    /// It has the workbook's formulas too, as a rule asks about them.
    whole: bool,
    /// Values came in that the results do not take into account yet.
    behind: bool,
}

impl Aside {
    fn new(session: &Session, probes: &[Probe]) -> Self {
        let mut calc = session.new_calc();
        let formulas = probes.iter().map(|probe| ready(session, probe)).collect();
        let whole = probes.iter().any(|probe| asks(&probe.formula));
        match calc.load(&book(session, probes, whole)).and_then(|()| calc.recalculate()) {
            Ok(_) => Self { calc: Some(calc), formulas, whole, ..Self::default() },
            Err(_) => Self::default(),
        }
    }

    /// Takes over what the workbook's cells show now. False when it is better made anew.
    pub fn follow(&mut self, changed: &[CellRef], value: impl Fn(CellRef) -> CellValue) -> bool {
        let Some(calc) = self.calc.as_mut().filter(|_| !self.whole && self.known.len() <= MOST)
        else {
            return false;
        };
        let edit = |&at: &CellRef| CellEdit { at, input: value(at).into() };
        let edits: Vec<CellEdit> = changed.iter().map(edit).collect();
        self.behind = true;
        calc.set_cells(&edits).is_ok()
    }

    /// Calculates formulas for the cells of a range, all in one go.
    fn learn(&mut self, asked: &[(&Probe, CellRange)], sheets: usize) {
        let Some(calc) = &mut self.calc else { return };
        let mut edits = Vec::new();
        for (probe, range) in asked {
            let Some(formula) = &self.formulas[probe.place] else { continue };
            for cell in cells(*range) {
                let at = CellRef { sheet: (sheets + probe.place) as u32, cell };
                if self.known.insert(at) {
                    let down = i64::from(cell.row) - i64::from(probe.first.row);
                    let right = i64::from(cell.col) - i64::from(probe.first.col);
                    let input = CellInput::formula(formula::shift(formula, down, right));
                    edits.push(CellEdit { at, input });
                }
            }
        }
        if (self.behind || !edits.is_empty())
            && calc.set_cells(&edits).and_then(|()| calc.recalculate()).is_err()
        {
            *self = Self::default();
        }
        self.behind = false;
    }
}

pub fn cells(range: CellRange) -> impl Iterator<Item = CellPos> + Clone {
    (range.start.row..=range.end.row).flat_map(move |row| {
        (range.start.col..=range.end.col).map(move |col| CellPos::new(row, col))
    })
}

/// What formulas of rules come to for the cells of a range each. A cell has nothing when it could not
/// be calculated.
pub fn work_out(
    session: &Session,
    probes: &[Probe],
    asked: &[(&Probe, CellRange)],
) -> Vec<BTreeMap<CellPos, CellValue>> {
    if asked.is_empty() || session.calc_problem().is_some() {
        return asked.iter().map(|_| BTreeMap::new()).collect();
    }
    let mut aside = session.aside.borrow_mut();
    let aside = aside.get_or_insert_with(|| Aside::new(session, probes));
    let sheets = session.order().len();
    aside.learn(asked, sheets);
    let read = |(probe, range): &(&Probe, CellRange)| {
        let Some(calc) = aside.calc.as_ref().filter(|_| aside.formulas[probe.place].is_some())
        else {
            return BTreeMap::new();
        };
        let at = |cell| CellRef { sheet: (sheets + probe.place) as u32, cell };
        cells(*range).filter_map(|cell| Some((cell, calc.value(at(cell)).ok()?))).collect()
    };
    asked.iter().map(read).collect()
}

/// Whether a formula uses one of [`ASKING`].
pub(crate) fn asks(formula: &str) -> bool {
    let mut found = false;
    if let Ok(expr) = sheet_trace::parse(formula) {
        expr.each(&mut |part| {
            found |=
                matches!(&part.kind, Kind::Call { name, .. } if ASKING.contains(&name.as_str()));
        });
    }
    found
}

/// The workbook, with values in place of its formulas unless it is `whole`, and a sheet for each
/// formula of a rule.
fn book(session: &Session, probes: &[Probe], whole: bool) -> CalcBook {
    let mut book = session.calc_book();
    let every = CellRange::new(
        CellPos::new(1, 1),
        CellPos::new(sheet_model::MAX_ROWS, sheet_model::MAX_COLS),
    );
    for (sheet, id) in book.sheets.iter_mut().zip(session.order()).filter(|_| !whole) {
        let shown = session.held(id, every).into_keys().map(|pos| (pos, session.value(id, pos)));
        let shown = shown.filter(|(_, value)| *value != CellValue::Blank);
        sheet.cells = shown.map(|(pos, value)| (pos, value.into())).collect();
    }
    let first = book.sheets.len() as u32;
    book.sheets.extend(probes.iter().map(|probe| CalcSheet {
        // From the letters that stand for nothing, so that nobody types it.
        name: format!("\u{e000}{}", probe.place),
        ..CalcSheet::default()
    }));
    // A rule's formula knows the names of its own sheet.
    for (at, probe) in (first..).zip(probes) {
        let own = session.index(&probe.sheet);
        let known: Vec<CalcName> =
            book.names.iter().filter(|name| own.is_some() && name.sheet == own).cloned().collect();
        book.names.extend(known.into_iter().map(|name| CalcName { sheet: Some(at), ..name }));
    }
    book
}

/// A rule's formula as it reads the same from another sheet, for one value: where it gives several,
/// the first counts, as in Excel.
fn ready(session: &Session, probe: &Probe) -> Option<String> {
    let expr = sheet_trace::parse(&probe.formula).ok()?;
    let own = Own {
        name: format!("{}!", crate::target::quoted(session.sheet_name(&probe.sheet))),
        at: session.index(&probe.sheet)? + 1,
        sheets: session.order().len(),
    };
    let placed = own.write(&probe.formula, &expr);
    let placed = formula::on_sheet(&placed, session.sheet_name(&probe.sheet));
    // The library takes no single value in INDEX.
    Some(format!("=IFERROR(INDEX({placed},1,1),{placed})"))
}

/// The sheet that a rule is on.
struct Own {
    name: String,
    at: u32,
    sheets: usize,
}

impl Own {
    /// Part of a formula, where what asks for the sheet that it is on is given this one.
    fn write(&self, text: &str, expr: &Expr) -> String {
        let mut out = String::new();
        let mut from = expr.span.start;
        let mut args = Vec::new();
        for child in expr.children() {
            let written = self.write(text, child);
            out.push_str(&text[from..child.span.start]);
            out.push_str(&written);
            from = child.span.end;
            args.push(written);
        }
        out.push_str(&text[from..expr.span.end]);
        let Kind::Call { name, .. } = &expr.kind else { return out };
        match (name.as_str(), args.split_first()) {
            ("SHEET", None) => self.at.to_string(),
            ("SHEETS", None) => self.sheets.to_string(),
            // An address that names its sheet stays.
            ("INDIRECT", Some((address, rest))) => {
                let rest: String = rest.iter().map(|arg| format!(",{arg}")).collect();
                let name = self.name.replace('"', "\"\"");
                format!(
                    "INDIRECT(IF(ISNUMBER(FIND(\"!\",{address})),\"\",\"{name}\")&{address}{rest})"
                )
            }
            _ => out,
        }
    }
}
