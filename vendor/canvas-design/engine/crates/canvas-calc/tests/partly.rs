//! A change runs only the formulas that it reaches. Here the same edits are made to two workbooks, one
//! that does so and one that runs everything each time, and they have to agree in all they say.

use canvas_calc::{Calc, Cell, Edit, Input, Name, Range, Recalc, Sheet, Value, Workbook};

/// Numbers that are the same at each run.
struct Chance(u64);

impl Chance {
    fn below(&mut self, most: u32) -> u32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 33) % u64::from(most)) as u32
    }

    fn one<'a>(&mut self, of: &[&'a str]) -> &'a str {
        of[self.below(of.len() as u32) as usize]
    }
}

/// What formulas there are beside plain ones.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Plain,
    /// A few that fill other cells or pick them as they run.
    Arrays,
    /// Many that fill other cells, in a sheet with room for them.
    Spills,
    /// Arrays as well as some that fail.
    Failures,
}

const ROWS: u32 = 12;
const COLS: u32 = 8;
const NAMES: [&str; COLS as usize] = ["A", "B", "C", "D", "E", "F", "G", "H"];

/// A cell to the left of a column, or now and then any, which can make a circle.
fn address(chance: &mut Chance, before: u32) -> String {
    let before = if chance.below(200) == 0 { COLS } else { before - 1 };
    let (row, col) = (1 + chance.below(ROWS), NAMES[chance.below(before.max(1)) as usize]);
    let sheet = "";
    let lock = chance.one(&["", "$"]);
    format!("{sheet}{col}{lock}{row}")
}

fn range(chance: &mut Chance, before: u32) -> String {
    let (a, b) = (1 + chance.below(ROWS), 1 + chance.below(ROWS));
    let (from, to) = (chance.below((before - 1).max(1)), chance.below((before - 1).max(1)));
    let (from, to) = (NAMES[from.min(to) as usize], NAMES[from.max(to) as usize]);
    match chance.below(8) {
        2 => format!("{from}{}:{from}{}", a.min(b), a.max(b)),
        _ => format!("{from}{}:{to}{}", a.min(b), a.max(b)),
    }
}

fn formula(chance: &mut Chance, at: Cell, kind: Kind) -> String {
    let (mut a, mut b) = (address(chance, at.col), address(chance, at.col));
    let (mut r, mut s) = (range(chance, at.col), range(chance, at.col));
    if at.sheet == 1 {
        // The other sheet reads this one, and never the other way around.
        let one = chance.below(8);
        [&mut a, &mut b, &mut r, &mut s].into_iter().skip(one as usize).for_each(|text| {
            *text = format!("Main!{text}");
        });
    }
    let n = 1 + chance.below(5);
    let which = match kind {
        Kind::Plain => chance.below(24),
        Kind::Arrays if chance.below(12) == 0 => 24 + chance.below(9),
        Kind::Arrays => chance.below(24),
        Kind::Spills if chance.below(3) == 0 => 26 + chance.below(2),
        Kind::Spills => chance.below(24),
        Kind::Failures => chance.below(36),
    };
    match which {
        0..=3 => format!("={a}+{b}"),
        4 => format!("={a}*{n}.1"),
        5 => format!("={a}&\"-\"&{b}"),
        6 => {
            // Whole columns, which are cut to the rows in use.
            let col = &r[..r.find(|c: char| c.is_ascii_digit()).unwrap_or(1)];
            format!("=SUM({r})+SUM({col}:{})", col.rsplit('!').next().unwrap_or(col))
        }
        7 => format!("=AVERAGE({r})"),
        8 => format!("=COUNT({r})+COUNTA({s})-COUNTBLANK({r})"),
        9 => format!("=IFERROR({a}/{b},\"none\")"),
        10 => format!("=IF({a}>{n},{b},SUM({r}))"),
        11 => format!("=SUMIF({r},\">{n}\")"),
        12 => format!("=COUNTIFS(Main!A1:A9,\"<{n}\",Main!B1:B9,\">0\")"),
        13 => format!("=SUBTOTAL(9,{r})"),
        14 => format!("=SUBTOTAL(103,{r})+{n}"),
        15 => format!("=MAX({r})-MIN({s})"),
        16 => format!("=IFERROR(VLOOKUP({n},A1:C{ROWS},2,FALSE),0)"),
        17 => format!("=IFERROR(INDEX(A1:C{ROWS},MATCH({n},A1:A{ROWS},0),3),{a})"),
        18 => format!("=Rate*{a}"),
        19 => "=SUM(Block)+Rate".to_string(),
        20 => format!("=ISTEXT({a})+ISERROR({b})*2+ISBLANK({a})*4"),
        21 => format!("=SUMPRODUCT({r}*1)"),
        22 => format!("=LEN({a})=LEN({b})"),
        23 => format!("=TODAY()-TODAY()+{a}"),
        24 => format!("=INDIRECT(\"A\"&{n})"),
        25 => format!("=SUM(OFFSET(A1,{n},0,2,2))"),
        26 => format!("=SEQUENCE({n})"),
        27 => format!("=SEQUENCE(IF(ISNUMBER({a}),MIN(3,ABS(INT({a}))+1),2),2)"),
        28 => format!("=B{n}:C{}", n + chance.below(6)),
        29 => format!("=SORT(A1:A{n})"),
        30 => format!("=LET(x,{a},x+{n})"),
        31 => format!("=SUM({a}#)"),
        32 => format!("=IFERROR({}#,{n})", a.replace('$', "")),
        33 => "=SUM(".to_string(),
        34 => format!("=NOSUCH({a})"),
        _ => format!("=ISFORMULA({a})"),
    }
}

fn input(chance: &mut Chance, at: Cell, kind: Kind) -> Input {
    // The first columns hold what the others read.
    let most = if at.col <= 3 { 6 } else { 20 };
    match chance.below(most) {
        0 => Input::Blank,
        1 => Input::Text(chance.one(&["", "word", "12", "TRUE"]).into()),
        2 => Input::Bool(chance.below(2) == 0),
        3..=5 => Input::Number(f64::from(chance.below(40)) / 10.0),
        _ => Input::Formula(formula(chance, at, kind)),
    }
}

fn book(chance: &mut Chance, kind: Kind) -> Workbook {
    let mut sheet = |at: u32, name: &str| {
        let mut cells = Vec::new();
        for row in 1..=ROWS {
            for col in 1..=COLS {
                let least = match kind {
                    Kind::Arrays => 1,
                    Kind::Spills => 2,
                    _ => 0,
                };
                if chance.below(4) > least {
                    cells.push((row, col, input(chance, Cell::new(at, row, col), kind)));
                }
            }
        }
        Sheet { name: name.into(), cells, ..Sheet::default() }
    };
    let mut sheets = vec![sheet(0, "Main"), sheet(1, "Other")];
    if chance.below(3) == 0 {
        sheets[0].hidden_rows = vec![2, 5];
    }
    let name = |name: &str, refers_to: &str| Name {
        name: name.into(),
        refers_to: refers_to.into(),
        sheet: None,
    };
    let names = vec![name("Rate", "Main!$A$1"), name("Block", "Main!$A$2:$B$6")];
    Workbook { sheets, names, ..Workbook::default() }
}

fn all(calc: &Calc) -> Vec<(Cell, Value)> {
    let sheet = |sheet| Range { sheet, top: 1, left: 1, bottom: 40, right: 20 };
    [0, 1].into_iter().flat_map(|at| calc.read(sheet(at))).collect()
}

fn same(partly: &Recalc, whole: &Recalc, when: &str) {
    let failed = |all: &Recalc| all.failed.iter().map(|f| (f.cell, f.error)).collect::<Vec<_>>();
    let changed = |all: &Recalc| -> Vec<_> {
        all.changed.iter().map(|c| (c.cell, c.before.clone(), c.after.clone())).collect()
    };
    let (a, b) = (failed(partly), failed(whole));
    let only = |x: &[(Cell, _)], y: &[(Cell, _)]| -> Vec<_> {
        x.iter().filter(|one| !y.contains(one)).copied().collect::<Vec<_>>()
    };
    assert!(a == b, "{when}: failed {:?} against {:?}", only(&a, &b), only(&b, &a));
    let (a, b) = (changed(partly), changed(whole));
    let only = |x: &[(Cell, Value, Value)], y: &[(Cell, Value, Value)]| -> Vec<_> {
        x.iter().filter(|one| !y.contains(one)).cloned().collect::<Vec<_>>()
    };
    assert!(a == b, "{when}: changed {:?} against {:?}", only(&a, &b), only(&b, &a));
}

/// How often only a part ran, out of how many times.
fn run(seed: u64, kind: Kind) -> (usize, usize) {
    let mut count = (0, 0);
    let mut chance = Chance(seed);
    let book = book(&mut chance, kind);
    let (mut partly, mut whole) = (Calc::load(&book).unwrap(), Calc::load(&book).unwrap());
    partly.run_reached_from(0);
    whole.run_reached_from(usize::MAX);
    same(&partly.recalculate().unwrap(), &whole.recalculate().unwrap(), "at first");
    for step in 0..40 {
        let few = 1 + chance.below(3);
        let edits: Vec<Edit> = (0..few)
            .map(|_| {
                let row = 1 + chance.below(ROWS);
                let cell = Cell::new(chance.below(2), row, 1 + chance.below(COLS));
                Edit { cell, input: input(&mut chance, cell, kind) }
            })
            .collect();
        if chance.below(5) == 0 {
            let copy = partly.fork().unwrap();
            // What is tried on a copy reaches neither.
            partly.preview(&edits).unwrap();
            partly = copy;
        }
        partly.set_cells(&edits).unwrap();
        whole.set_cells(&edits).unwrap();
        if chance.below(6) == 0 {
            // Two changes at once.
            continue;
        }
        let when = format!("seed {seed}, step {step}, {edits:?}");
        same(&partly.recalculate().unwrap(), &whole.recalculate().unwrap(), &when);
        count = (count.0 + usize::from(partly.ran_reached()), count.1 + 1);
        assert!(all(&partly) == all(&whole), "{when}");
        assert_eq!(partly.failed(), whole.failed());
        for row in 1..=ROWS {
            for col in 1..=COLS {
                let cell = Cell::new(chance.below(2), row, col);
                assert_eq!(partly.dependents(cell), whole.dependents(cell));
                assert_eq!(partly.precedents(cell), whole.precedents(cell));
            }
        }
    }
    count
}

fn runs(seeds: std::ops::Range<u64>, kind: Kind) -> f64 {
    let counts = seeds.map(|seed| run(seed, kind));
    let (partly, all) = counts.fold((0, 0), |sum, one| (sum.0 + one.0, sum.1 + one.1));
    println!("{partly} of {all}");
    if Calc::year_turns() {
        return 1.0;
    }
    partly as f64 / all as f64
}

#[test]
fn a_change_gives_what_running_everything_gives() {
    assert!(runs(0..12, Kind::Plain) > 0.5);
}

#[test]
fn so_it_does_with_arrays() {
    assert!(runs(1000..1012, Kind::Arrays) > 0.3);
}

#[test]
fn so_it_does_with_arrays_that_fill_cells_others_read() {
    runs(7000..7030, Kind::Spills);
}

#[test]
fn an_array_that_is_put_again_reaches_who_reads_its_other_cells() {
    let formula = |text: &str| Input::Formula(text.into());
    let cells = vec![
        (1, 1, formula("=SEQUENCE(3)*E1")),
        (1, 3, formula("=A3*1")),
        (1, 5, Input::Number(1.0)),
    ];
    let sheets = vec![Sheet { name: "Main".into(), cells, ..Sheet::default() }];
    let mut calc = Calc::load(&Workbook { sheets, ..Workbook::default() }).unwrap();
    calc.run_reached_from(0);
    calc.recalculate().unwrap();
    let mut set = |edits: &[(u32, u32, Input)]| {
        let edit = |(row, col, input): &(u32, u32, Input)| Edit {
            cell: Cell::new(0, *row, *col),
            input: input.clone(),
        };
        calc.set_cells(&edits.iter().map(edit).collect::<Vec<_>>()).unwrap();
        calc.recalculate().unwrap();
        calc.value(Cell::new(0, 1, 3))
    };
    assert_eq!(set(&[(1, 1, formula("=SEQUENCE(3)*10*E1"))]), Value::Number(30.0));
    assert_eq!(set(&[(1, 5, Input::Number(2.0)), (2, 1, Input::Blank)]), Value::Number(60.0));
}

#[test]
fn so_it_does_with_formulas_that_fail() {
    runs(4000..4006, Kind::Failures);
}

/// On a copy where only some cells count, those hold what they hold when everything runs.
#[test]
fn values_tried_for_a_few_cells_are_the_same() {
    for seed in 6000..6060 {
        let kind = [Kind::Plain, Kind::Spills, Kind::Arrays][seed as usize % 3];
        let mut chance = Chance(seed);
        let book = book(&mut chance, kind);
        let mut whole = Calc::load(&book).unwrap();
        whole.run_reached_from(0);
        whole.recalculate().unwrap();
        let mut few = whole.fork().unwrap();
        whole.run_reached_from(usize::MAX);
        let mut cells: Vec<Cell> = (0..3)
            .map(|_| Cell::new(chance.below(2), 1 + chance.below(ROWS), 1 + chance.below(COLS)))
            .collect();
        few.only_for(&cells);
        for step in 0..30 {
            if chance.below(10) == 0 {
                // Others count from here on.
                cells = (1..=3).map(|at| Cell::new(0, 1 + chance.below(ROWS), at * 2)).collect();
                few.only_for(&cells);
            }
            let at = Cell::new(chance.below(2), 1 + chance.below(ROWS), 1 + chance.below(3));
            let input = match chance.below(8) {
                0 => input(&mut chance, at, kind),
                n => Input::Number(f64::from(n)),
            };
            let edits = [Edit { cell: at, input }];
            for calc in [&mut few, &mut whole] {
                calc.set_cells(&edits).unwrap();
                calc.recalculate().unwrap();
            }
            for cell in &cells {
                assert_eq!(few.value(*cell), whole.value(*cell), "{seed} {step} {edits:?}");
            }
        }
    }
}

/// `cargo test --release -p canvas-calc --test partly -- --ignored`, after a change to `partly.rs`.
#[test]
#[ignore = "takes a minute"]
fn so_it_does_many_times() {
    runs(2000..2400, Kind::Plain);
    runs(3000..3500, Kind::Arrays);
    runs(8000..8400, Kind::Spills);
    runs(5000..5100, Kind::Failures);
}

/// A formula that is like the one above it is not read again. A line break at the end keeps it from
/// being taken for one, so the second sheet of formulas is read one by one.
#[test]
fn a_filled_column_is_what_its_formulas_are_one_by_one() {
    let formulas = [
        "=A{r}*B{r}+Rate",
        "=SUM(A{r}:C{r})&\"A{r}\"",
        "=ROUND(A{r}*Twice,2)",
        "=SUMIFS(A$1:A$20,B$1:B$20,\">\"&B{r})",
        "=SUM(A$1:A{r})",
        "=SUM(A:A)+A{r}",
        "=SUM(Whole)+A{r}",
        "=SUBTOTAL(109,A{r}:A{n})",
        "=Down+1",
        "=AGGREGATE(9,5,A{r}:A{n})",
        "=IFERROR(VLOOKUP(A{r},$A$1:$C$20,3,FALSE),\"none\")",
        "=LET(x,A{r},x*2)",
        "=SEQUENCE(1,2)*A{r}",
        "=NOSUCH(A{r})",
        "=A{r}+",
        "=INDEX(A{r}:C{r},1,2)",
        "=SUMIF(A{r}:A{n},\">3\",B{r})",
        "=log10(a{r}+1)",
        "=\u{1}A{r}",
    ];
    let load = |end: &str| {
        let mut cells = Vec::new();
        for row in 1..=20 {
            for col in 1..=3 {
                cells.push((row, col, Input::Number(f64::from(row * 7 % 11 + col))));
            }
            for (at, formula) in (0..).zip(formulas) {
                let text = formula.replace("{r}", &row.to_string());
                let text = text.replace("{n}", &(row + 2).to_string()) + end;
                cells.push((row, 5 + at * 3, Input::Formula(text)));
            }
        }
        let sheet = |name: &str, cells| Sheet {
            name: name.into(),
            cells,
            hidden_rows: vec![4, 9],
            ..Sheet::default()
        };
        let sheets = vec![sheet("Main", cells.clone()), sheet("Other", cells)];
        let name = |name: &str, refers_to: &str| Name {
            name: name.into(),
            refers_to: refers_to.into(),
            sheet: None,
        };
        let names = vec![
            name("Rate", "Main!$A$1"),
            name("Twice", "2"),
            name("Whole", "Main!$B:$B"),
            name("Down", "Main!A2"),
        ];
        let mut calc = Calc::load(&Workbook { sheets, names, ..Workbook::default() }).unwrap();
        calc.recalculate().unwrap();
        calc
    };
    let (filled, single) = (load(""), load("\n"));
    let all = |calc: &Calc| -> Vec<(Cell, Value)> {
        let sheet = |sheet| Range { sheet, top: 1, left: 1, bottom: 40, right: 80 };
        [0, 1].into_iter().flat_map(|at| calc.read(sheet(at))).collect()
    };
    for (a, b) in all(&filled).into_iter().zip(all(&single)) {
        assert_eq!(a, b);
    }
    assert_eq!(all(&filled).len(), all(&single).len());
    assert_eq!(filled.failed(), single.failed());
    for (cell, _) in all(&filled) {
        assert_eq!(filled.precedents(cell), single.precedents(cell));
    }
}
