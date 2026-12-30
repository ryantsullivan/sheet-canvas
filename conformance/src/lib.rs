//! The calculation conformance suite. Each fixture is a workbook that Excel calculated and saved;
//! the engine recalculates it and every formula cell must come out as Excel had it. See README.md.

pub mod arrays;
pub mod blanks;
pub mod computed;
pub mod engine;
pub mod fixtures;
pub mod functions;
pub mod report;
pub mod workbook;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use workbook::{Cell, Value, Workbook};

/// Two numbers this close, relative to their size, count as equal: about 11 significant digits,
/// where Excel shows 15.
pub const TOLERANCE: f64 = 1e-11;

/// Up to here a number is counted as close, not wrong. IRR, XIRR, RATE and the inverse
/// distributions are found by trial, and Excel itself stops after 7 to 10 digits.
pub const CLOSE: f64 = 1e-7;

/// These change on every recalculation, so Excel's saved value can't be reproduced.
const RANDOM: [&str; 3] = ["RAND", "RANDARRAY", "RANDBETWEEN"];

#[derive(Clone, Debug)]
pub struct Mismatch {
    pub sheet: String,
    pub cell: String,
    pub formula: String,
    pub excel: Value,
    pub engine: Value,
}

#[derive(Clone, Debug, Default)]
pub struct Outcome {
    /// Formula cells compared.
    pub compared: usize,
    /// Formula cells left out because they depend on chance.
    pub skipped: usize,
    /// Formula cells that agree to at least 7 digits but not to 11.
    pub close: usize,
    pub mismatches: Vec<Mismatch>,
    /// Per function: formula cells that use it, and how many of those disagree.
    pub functions: std::collections::BTreeMap<String, (usize, usize)>,
    /// Set when the workbook could not be loaded or recalculated at all.
    pub failure: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Same,
    Close,
    Different,
}

pub fn judge(excel: &Value, engine: &Value) -> Verdict {
    let same = match (excel, engine) {
        (Value::Number(a), Value::Number(b)) => {
            let (scale, gap) = (a.abs().max(b.abs()), (a - b).abs());
            if gap <= scale * TOLERANCE {
                return Verdict::Same;
            }
            return if gap <= scale * CLOSE { Verdict::Close } else { Verdict::Different };
        }
        // A formula that returns nothing is saved as an empty string.
        (Value::Blank, Value::Text(t)) | (Value::Text(t), Value::Blank) => t.is_empty(),
        _ => excel == engine,
    };
    if same { Verdict::Same } else { Verdict::Different }
}

/// Recalculates one workbook and compares it. A panic in the engine is a failure, not a crash.
pub fn check(path: &Path) -> Outcome {
    let run = catch_unwind(AssertUnwindSafe(|| -> workbook::Result<Outcome> {
        let expected = workbook::read(path)?;
        let now = saved_at(&expected).unwrap_or(0);
        let actual = engine::recalculate(&expected, now)?;
        compare(&expected, &actual)
    }));
    let failure = match run {
        Ok(Ok(outcome)) => return outcome,
        Ok(Err(error)) => error.to_string(),
        Err(_) => "the engine panicked".to_string(),
    };
    Outcome { failure: Some(failure), ..Outcome::default() }
}

fn compare(expected: &Workbook, actual: &engine::Recalculated) -> workbook::Result<Outcome> {
    let mut out = Outcome::default();
    for (index, sheet) in expected.sheets.iter().enumerate() {
        for (&(row, column), Cell { value, formula, .. }) in &sheet.cells {
            let Some(formula) = formula else { continue };
            let used = functions::used(formula);
            if used.iter().any(|f| RANDOM.contains(&f.as_str())) {
                out.skipped += 1;
                continue;
            }
            out.compared += 1;
            let got = actual.value(index, row, column)?;
            let verdict = judge(value, &got);
            out.close += usize::from(verdict == Verdict::Close);
            let agrees = verdict != Verdict::Different;
            for name in used {
                let count = out.functions.entry(name).or_default();
                count.0 += 1;
                count.1 += usize::from(!agrees);
            }
            if !agrees {
                out.mismatches.push(Mismatch {
                    sheet: sheet.name.clone(),
                    cell: workbook::address(row, column),
                    formula: formula.clone(),
                    excel: value.clone(),
                    engine: got,
                });
            }
        }
    }
    Ok(out)
}

/// When Excel last calculated the workbook, for TODAY and NOW. A METADATA sheet that saved its own
/// `=NOW()` is exact; otherwise the time of the last save, which can miss the author's time zone.
fn saved_at(workbook: &Workbook) -> Option<i64> {
    let noted = workbook.sheets.iter().find(|s| s.name.eq_ignore_ascii_case("metadata"));
    let serial = noted.and_then(|sheet| {
        sheet.cells.iter().find_map(|(&(row, column), cell)| {
            let is_label = column == 1 && cell.value == Value::Text("NOW".into());
            match sheet.cells.get(&(row, 2)).map(|c| &c.value) {
                Some(Value::Number(n)) if is_label => Some(*n),
                _ => None,
            }
        })
    });
    match serial {
        Some(serial) => Some(((serial - 25569.0) * 86_400_000.0).round() as i64),
        None => parse_utc(&workbook.origin.modified),
    }
}

/// `2024-03-01T10:20:30Z` as milliseconds since 1970.
fn parse_utc(s: &str) -> Option<i64> {
    let n = |range: std::ops::Range<usize>| s.get(range)?.parse::<i64>().ok();
    let (y, m, d) = (n(0..4)?, n(5..7)?, n(8..10)?);
    let (hour, minute, second) = (n(11..13)?, n(14..16)?, n(17..19)?);
    // Days from the civil calendar, counting years from March.
    let (y, m) = if m > 2 { (y, m - 3) } else { (y - 1, m + 9) };
    let days = 365 * y + y / 4 - y / 100 + y / 400 + (153 * m + 2) / 5 + d - 1 - 719_468;
    Some((((days * 24 + hour) * 60 + minute) * 60 + second) * 1000)
}

/// Checks every path on all cores, in order. Threads get a large stack because the engine recurses
/// along chains of dependent cells.
pub fn check_all(paths: &[std::path::PathBuf]) -> Vec<Outcome> {
    let next = AtomicUsize::new(0);
    let done = Mutex::new(vec![Outcome::default(); paths.len()]);
    let workers = std::thread::available_parallelism().map_or(2, usize::from);
    std::thread::scope(|scope| {
        for _ in 0..workers {
            std::thread::Builder::new()
                .stack_size(256 << 20)
                .spawn_scoped(scope, || {
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(path) = paths.get(i) else { break };
                        let outcome = check(path);
                        done.lock().unwrap_or_else(|e| e.into_inner())[i] = outcome;
                    }
                })
                .expect("a worker thread starts");
        }
    });
    done.into_inner().unwrap_or_else(|e| e.into_inner())
}
