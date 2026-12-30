//! The interface, natively: values, changes, errors, names, tables, the graph and copies.

use canvas_calc::*;

const A1: Cell = Cell { sheet: 0, row: 1, col: 1 };

fn at(row: u32, col: u32) -> Cell {
    Cell::new(0, row, col)
}

/// `"=…"` is a formula, anything else text.
fn input(text: &str) -> Input {
    match text.strip_prefix('=') {
        Some(_) => Input::formula(text),
        None => Input::Text(text.into()),
    }
}

fn sheet(name: &str, cells: Vec<(u32, u32, Input)>) -> Sheet {
    Sheet { name: name.into(), cells, ..Sheet::default() }
}

fn one_sheet(cells: Vec<(u32, u32, Input)>) -> Workbook {
    Workbook { sheets: vec![sheet("Model", cells)], ..Workbook::default() }
}

fn ready(book: &Workbook) -> Calc {
    let mut calc = Calc::load(book).unwrap();
    calc.recalculate().unwrap();
    calc
}

fn edit(cell: Cell, input: Input) -> Edit {
    Edit { cell, input }
}

/// The value of one formula in an otherwise empty workbook.
fn alone(formula: &str) -> Value {
    ready(&one_sheet(vec![(1, 1, Input::formula(formula))])).value(A1)
}

#[test]
fn inputs_keep_their_type() {
    let calc = ready(&one_sheet(vec![
        (1, 1, Input::Text("1/2".into())),
        (2, 1, Input::Text("=A1".into())),
        (3, 1, Input::Text("TRUE".into())),
        (4, 1, Input::Bool(true)),
        (5, 1, Input::Number(0.1)),
        (6, 1, Input::Error(ErrorKind::Na)),
        (7, 1, Input::Number(f64::NAN)),
        (8, 1, Input::formula("=ISTEXT(A1)")),
        (9, 1, Input::Text("me@mail.example".into())),
    ]));
    assert_eq!(calc.value(at(1, 1)), Value::Text("1/2".into()));
    assert_eq!(calc.value(at(2, 1)), Value::Text("=A1".into()));
    assert_eq!(calc.value(at(3, 1)), Value::Text("TRUE".into()));
    assert_eq!(calc.value(at(4, 1)), Value::Bool(true));
    assert_eq!(calc.value(at(5, 1)), Value::Number(0.1));
    assert_eq!(calc.value(at(6, 1)), Value::Error(ErrorKind::Na));
    assert_eq!(calc.value(at(7, 1)), Value::Error(ErrorKind::Num));
    assert_eq!(calc.value(at(8, 1)), Value::Bool(true));
    assert_eq!(calc.value(at(9, 1)), Value::Text("me@mail.example".into()));
    assert_eq!(calc.value(Cell::new(9, 1, 1)), Value::Blank);
}

#[test]
fn a_recalculation_says_what_changed() {
    let mut calc = Calc::load(&one_sheet(vec![
        (1, 1, Input::Number(10.0)),
        (1, 2, Input::formula("=A1*2")),
        (1, 3, Input::formula("=B1+1")),
        (2, 2, Input::formula("=5*5")),
    ]))
    .unwrap();
    let first = calc.recalculate().unwrap();
    let cells: Vec<Cell> = first.changed.iter().map(|c| c.cell).collect();
    assert_eq!(cells, [at(1, 2), at(1, 3), at(2, 2)], "every computed cell after a load");

    calc.set_cells(&[edit(A1, Input::Number(20.0))]).unwrap();
    let second = calc.recalculate().unwrap();
    let change = |cell, before: f64, after: f64| Change {
        cell,
        before: Value::Number(before),
        after: Value::Number(after),
    };
    assert_eq!(
        second.changed,
        [change(A1, 10.0, 20.0), change(at(1, 2), 20.0, 40.0), change(at(1, 3), 21.0, 41.0)]
    );
    assert_eq!(calc.recalculate().unwrap().changed, []);

    // A formula replaced by an input, and one cleared.
    calc.set_cells(&[edit(at(1, 2), Input::Number(1.0)), edit(at(2, 2), Input::Blank)]).unwrap();
    let third = calc.recalculate().unwrap();
    assert_eq!(third.changed[0], change(at(1, 2), 40.0, 1.0));
    assert_eq!(third.changed[1], change(at(1, 3), 41.0, 2.0));
    assert_eq!(third.changed[2].after, Value::Blank);
    // An input edited twice, back to what it was, has not changed.
    calc.set_cells(&[edit(A1, Input::Number(5.0))]).unwrap();
    calc.set_cells(&[edit(A1, Input::Number(20.0))]).unwrap();
    assert_eq!(calc.recalculate().unwrap().changed, []);
}

#[test]
fn a_bad_edit_changes_nothing() {
    let mut calc = ready(&one_sheet(vec![(1, 1, Input::Number(1.0))]));
    let bad = [edit(A1, Input::Number(2.0)), edit(at(0, 1), Input::Number(2.0))];
    assert!(calc.set_cells(&bad).unwrap_err().0.contains("outside the sheet"));
    assert!(calc.set_cells(&[edit(Cell::new(1, 1, 1), Input::Blank)]).is_err());
    assert!(calc.set_cells(&[edit(at(1, LAST_COLUMN + 1), Input::Blank)]).is_err());
    calc.recalculate().unwrap();
    assert_eq!(calc.value(A1), Value::Number(1.0));
}

#[test]
fn errors_are_told_apart() {
    assert_eq!(alone("=1/0"), Value::Error(ErrorKind::Div0));
    assert_eq!(alone("=A1+1"), Value::Error(ErrorKind::Circular));
    assert_eq!(alone("=SUMM(1,2)"), Value::Error(ErrorKind::Name));
    assert_eq!(alone("=1+*2"), Value::Error(ErrorKind::Unreadable));
    assert_eq!(alone("="), Value::Error(ErrorKind::Unreadable));
    assert_eq!(alone("=Missing!A1"), Value::Error(ErrorKind::Ref));
    assert_eq!(alone("=MATCH(1,B1:B3,0)"), Value::Error(ErrorKind::Na));
    for kind in ["#DIV/0!", "#N/A", "#CIRC!", "#UNSUPPORTED!", "#ERROR!"] {
        assert_eq!(ErrorKind::from_code(kind).unwrap().code(), kind);
    }
}

#[test]
fn a_formula_that_cannot_be_read_says_why() {
    let calc = ready(&one_sheet(vec![
        (1, 1, input("=1+*2")),
        (2, 1, input("=A1+1")),
        (3, 1, input("=LEN(1,2,3)")),
        (4, 1, input("=1/0")),
    ]));
    assert_eq!(calc.value(at(2, 1)), Value::Error(ErrorKind::Unreadable));
    let failed = calc.failed();
    let cells: Vec<Cell> = failed.iter().map(|f| f.cell).collect();
    assert_eq!(cells, [A1, at(3, 1)]);
    assert!(failed.iter().all(|f| f.error == ErrorKind::Unreadable && !f.why.is_empty()));
}

#[test]
fn an_unsupported_function_is_never_a_number() {
    let mut calc = Calc::load(&one_sheet(vec![
        (1, 1, Input::formula("=IFERROR(CUBEVALUE(\"x\",B1),0)")),
        (1, 3, Input::formula("=A1+1")),
    ]))
    .unwrap();
    let recalc = calc.recalculate().unwrap();
    assert_eq!(calc.value(A1), Value::Error(ErrorKind::Unsupported));
    assert_eq!(calc.value(at(1, 3)), Value::Error(ErrorKind::Unsupported));
    assert_eq!(recalc.failed.len(), 1);
    assert_eq!(
        (recalc.failed[0].cell, &recalc.failed[0].uses[..]),
        (A1, &["CUBEVALUE".into()][..])
    );
    // Still on the graph, and in a copy.
    assert_eq!(calc.dependents(at(1, 2)), [A1]);
    assert_eq!(calc.fork().unwrap().failed(), recalc.failed);

    calc.set_cells(&[edit(A1, Input::formula("=2"))]).unwrap();
    assert_eq!(calc.recalculate().unwrap().failed, []);
    assert_eq!(calc.value(at(1, 3)), Value::Number(3.0));
}

#[test]
fn arrays_spill_and_shrink() {
    let mut calc = ready(&one_sheet(vec![
        (1, 1, Input::Number(3.0)),
        (1, 2, Input::formula("=SEQUENCE(A1)")),
        (1, 4, Input::formula("=SUM(B1#)")),
        (1, 5, Input::formula("=B3*10")),
    ]));
    assert_eq!(calc.value(at(3, 2)), Value::Number(3.0));
    assert_eq!(calc.value(at(1, 4)), Value::Number(6.0));
    assert_eq!(calc.precedents(at(3, 2)).references[0].range, at(1, 2).into());
    assert_eq!(calc.dependents(at(1, 2)), [at(1, 4), at(1, 5)]);

    calc.set_cells(&[edit(A1, Input::Number(2.0))]).unwrap();
    let shrunk = calc.recalculate().unwrap();
    assert_eq!(calc.value(at(3, 2)), Value::Blank);
    let gone = shrunk.changed.iter().find(|c| c.cell == at(3, 2)).unwrap();
    assert_eq!((&gone.before, &gone.after), (&Value::Number(3.0), &Value::Blank));

    // Typing over a spilled cell blocks the array; clearing it lets the array back.
    calc.set_cells(&[edit(at(2, 2), Input::Text("x".into()))]).unwrap();
    calc.recalculate().unwrap();
    assert_eq!(calc.value(at(1, 2)), Value::Error(ErrorKind::Spill));
    calc.set_cells(&[edit(at(2, 2), Input::Blank)]).unwrap();
    calc.recalculate().unwrap();
    assert_eq!(calc.value(at(2, 2)), Value::Number(2.0));
    // Replacing the array takes back all it spilled.
    calc.set_cells(&[edit(at(1, 2), Input::Number(7.0))]).unwrap();
    calc.recalculate().unwrap();
    assert_eq!(calc.value(at(2, 2)), Value::Blank);
}

fn name(name: &str, refers_to: &str, sheet: Option<u32>) -> Name {
    Name { name: name.into(), refers_to: refers_to.into(), sheet }
}

#[test]
fn names_stand_for_cells_constants_and_formulas() {
    let book = Workbook {
        sheets: vec![
            sheet("My inputs", vec![(1, 1, Input::Number(100.0)), (2, 1, Input::Number(50.0))]),
            sheet(
                "Calc",
                vec![
                    (1, 1, Input::formula("=Price*(1-Discount)")),
                    (2, 1, Input::formula("=SUM(Costs)")),
                    (3, 1, Input::formula("=NetPrice")),
                    (4, 1, Input::formula("=Local")),
                    (5, 1, Input::formula("=Twice(4)")),
                    (6, 1, Input::formula("=IFERROR(Shifting,1)")),
                    (7, 1, Input::formula("=Greeting&\"!\"")),
                ],
            ),
        ],
        names: vec![
            name("Price", "='My inputs'!$A$1", None),
            name("Costs", "'My inputs'!$A:$A", None),
            name("Discount", "0.25", None),
            name("NetPrice", "=Price*(1-Discount)", None),
            name("Local", "=$A$1", Some(1)),
            name("Twice", "=LAMBDA(x,x*2)", None),
            name("Shifting", "='My inputs'!A1*2", None),
            name("Greeting", "=\"hello\"", None),
        ],
        ..Workbook::default()
    };
    let calc = ready(&book);
    let value = |row| calc.value(Cell::new(1, row, 1));
    assert_eq!(value(1), Value::Number(75.0));
    assert_eq!(value(2), Value::Number(150.0));
    assert_eq!(value(3), Value::Number(75.0));
    assert_eq!(value(4), Value::Number(75.0));
    assert_eq!(value(5), Value::Number(8.0));
    // Relative references are offsets from A1, as in Excel: five rows down, it means a blank cell.
    assert_eq!(value(6), Value::Number(0.0));
    assert_eq!(value(7), Value::Text("hello!".into()));

    // References come through names, and carry the name the formula used.
    let price = Cell::new(0, 1, 1);
    let reads = calc.precedents(Cell::new(1, 3, 1));
    assert_eq!(
        reads.references,
        [Reference { range: price.into(), name: Some("NetPrice".into()) }]
    );
    let readers = calc.dependents(price);
    assert_eq!(readers, [1, 2, 3].map(|row| Cell::new(1, row, 1)));
    let copy = calc.fork().unwrap();
    assert_eq!(copy.value(Cell::new(1, 3, 1)), Value::Number(75.0));
}

/// The workbook of the names, with these formulas down column A of its first sheet.
fn with_names(names: Vec<Name>, formulas: &[&str]) -> Calc {
    let cells = (1..).zip(formulas).map(|(row, f)| (row, 1, Input::formula(*f))).collect();
    let other = vec![(1, 1, Input::Number(7.0)), (3, 2, Input::Number(9.0))];
    let sheets = vec![sheet("Model", cells), sheet("Other", other)];
    ready(&Workbook { sheets, names, ..Workbook::default() })
}

#[test]
fn names_mean_what_excel_means_by_them() {
    let names = vec![
        name("Later", "=Base+1", None),
        name("Base", "=Other!$A$1", None),
        name("Here", "=ROW()", None),
        name("Offset_", "=Other!B2", None),
        name("List", "=SEQUENCE(Other!$A$1)", None),
        name("Prénom", "=5", None),
        name("Twice", "=LAMBDA(x,x*2)", None),
        name("Sum", "=1+2", None),
        name("Remote", "=INDIRECT(\"Other!A1\")", None),
    ];
    let formulas = [
        "=Later",
        "=Offset_+1000",
        "=Here",
        "=SUM(List)",
        "=Prénom*2",
        "=LET(y,5,Twice(3)+y)",
        "=LAMBDA(a,Twice(a)+a)(5)",
        "=LET(x,1,f,LAMBDA(z,Twice(z+x)+x),f(1))",
        "=Sum*2",
        "=Remote",
        "=Twice(Twice(1))",
    ];
    let calc = with_names(names, &formulas);
    let want = [8.0, 1009.0, 3.0, 28.0, 10.0, 11.0, 15.0, 5.0, 6.0, 7.0, 4.0];
    for ((row, formula), want) in (1..).zip(formulas).zip(want) {
        assert_eq!(calc.value(at(row, 1)), Value::Number(want), "{formula}");
    }
    assert_eq!(calc.failed(), []);
}

#[test]
fn a_name_that_cannot_be_used_fails_its_users_and_says_why() {
    let names = vec![
        name("First", "=Second+1", None),
        name("Second", "=IFERROR(CUBEVALUE(1),0)", None),
        name("Safe", "=LAMBDA(x,IFERROR(CUBEVALUE(x),0))", None),
        name("Round", "=About", None),
        name("About", "=Round", None),
        name("Broken", "=1+*2", None),
        name("Empty", "", None),
        name("A1", "=1", None),
    ];
    let formulas = [
        "=IFERROR(First,0)",
        "=IFERROR(Safe(1),0)",
        "=IFERROR(Round,0)",
        "=IFERROR(Broken,0)",
        "=IFERROR(Empty,0)",
        "=1",
    ];
    let calc = with_names(names, &formulas);
    let failed = calc.failed();
    let said: Vec<_> =
        failed.iter().map(|f| (f.cell.row, f.error.code(), &f.uses[0][..])).collect();
    assert_eq!(
        said,
        [
            (1, "#UNSUPPORTED!", "CUBEVALUE"),
            (2, "#UNSUPPORTED!", "CUBEVALUE"),
            (3, "#UNSUPPORTED!", "Round"),
            (4, "#ERROR!", "Broken"),
            (5, "#ERROR!", "Empty"),
        ]
    );
    assert!(failed[2].why.contains("refers to itself"), "{}", failed[2].why);
    assert_eq!(calc.value(at(6, 1)), Value::Number(1.0));
}

#[test]
fn a_failure_reaches_every_cell_that_depends_on_it() {
    let mut calc = ready(&one_sheet(vec![
        (1, 1, input("=CUBEVALUE(1)")),
        (1, 2, input("=IFERROR(A1,0)")),
        (1, 3, input("=COUNT(A1:A9)")),
        (1, 4, input("=ISERROR(B1)")),
        (1, 5, input("=SUMIF(A:A,\">0\")")),
        (1, 6, input("=SEQUENCE(2)+C1")),
        (1, 7, input("=COUNT(F2)")),
        (1, 8, input("=1+1")),
    ]));
    for cell in [at(1, 2), at(1, 3), at(1, 4), at(1, 5), at(1, 6), at(1, 7)] {
        assert_eq!(calc.value(cell), Value::Error(ErrorKind::Unsupported), "{cell:?}");
    }
    assert_eq!(calc.value(at(1, 8)), Value::Number(2.0));
    assert_eq!(calc.failed().len(), 1);
    calc.set_cells(&[edit(A1, Input::Number(4.0))]).unwrap();
    let mended = calc.recalculate().unwrap();
    assert_eq!(mended.failed, []);
    assert_eq!(calc.value(at(1, 3)), Value::Number(1.0));
    assert_eq!(calc.value(at(2, 6)), Value::Number(3.0));
}

#[test]
fn a_failure_in_a_cell_picked_as_the_formula_runs_is_not_hidden() {
    let mut names = vec![
        name("First", "=Other!$B$1", None),
        name("Last", "=Other!$B$3", None),
        name("C_0", "=Other!$B$2", None),
    ];
    names.extend((1..40).map(|n| name(&format!("C_{n}"), &format!("=C_{}", n - 1), None)));
    let hiding = [
        "=COUNT(First:Last)",
        "=IFERROR(SUMIF(Other!A1:A3,1,Other!B1),0)",
        "=IFERROR(C_39,0)",
        "=IFERROR(INDIRECT(\"Other!B2\"),0)",
        "=COUNT(OFFSET(Other!B1,0,0,3,1))",
        "=IFERROR(A7,0)",
        "=INDIRECT(\"Other!B2\")",
    ];
    let sure = ["=SUM(OFFSET(Other!A1,0,0,3,1))", "=SUM(First:First)+1"];
    let cells = |list: &[&str], row: u32| {
        (0..).zip(list).map(|(n, f)| (row + n, 1, Input::formula(*f))).collect::<Vec<_>>()
    };
    let mut main = cells(&hiding, 1);
    main.extend(cells(&sure, 20));
    main.push((1, 5, input("=INDIRECT(\"Other!B1:B3\")*1")));
    let other = vec![(1, 1, Input::Number(1.0)), (2, 2, input("=CUBEVALUE(1)"))];
    let sheets = vec![sheet("Model", main), sheet("Other", other)];
    let calc = ready(&Workbook { sheets, names, ..Workbook::default() });
    for (row, formula) in (1..).zip(hiding) {
        assert_eq!(calc.value(at(row, 1)), Value::Error(ErrorKind::Unsupported), "{formula}");
    }
    for (row, formula) in (20..).zip(sure) {
        assert_eq!(calc.value(at(row, 1)), Value::Number(1.0), "{formula}");
    }
    assert_eq!(calc.value(at(2, 5)), Value::Error(ErrorKind::Unsupported));
    assert_eq!(calc.failed().len(), 1, "{:?}", calc.failed());
    let summed = calc.precedents(at(2, 1));
    assert!(!summed.dynamic);
    assert!(summed.references.iter().any(|r| r.range == Range::new(1, (1, 2), (3, 2))));
}

#[test]
fn a_range_of_unknown_values_reaches_every_reader() {
    let mut book = one_sheet(vec![
        (1, 1, Input::Number(1.0)),
        (1, 3, input("=IFERROR(SUM(A:A),0)")),
        (1, 4, input("=C1&\"\"")),
        (1, 5, input("=A500000+1")),
        (1, 6, input("=INDIRECT(\"A9\")")),
        (1, 7, input("=A1+1")),
    ]);
    book.unknown = vec![Range::new(0, (5, 1), (900_000, 2))];
    let calc = ready(&book);
    for col in 3..=6 {
        assert_eq!(calc.value(at(1, col)), Value::Error(ErrorKind::Unreadable), "{col}");
    }
    assert_eq!(calc.value(at(1, 7)), Value::Number(2.0));
    assert_eq!(calc.failed(), []);
    book.unknown = vec![Range { sheet: 0, top: 0, left: 1, bottom: u32::MAX, right: 2 }];
    assert!(Calc::load(&book).err().unwrap().0.contains("outside the workbook"));
}

#[test]
fn the_ranges_of_sumif_are_the_same_size() {
    let mut book = one_sheet(vec![
        (5, 1, Input::Number(1.0)),
        (5, 2, input("=CUBEVALUE(1)")),
        (1, 3, input("=IFERROR(SUMIF(A1:A5,1,B1:B3),0)")),
        (1, 5, input("=SUMIF(A1:A3,1,B1:B5)")),
        (1, 4, input("=IFERROR(AVERAGEIF(A1:A5,1,Amounts),0)")),
    ]);
    book.names = vec![name("Amounts", "=Model!$B$1", None)];
    let calc = ready(&book);
    assert_eq!(calc.value(at(1, 3)), Value::Error(ErrorKind::Unsupported));
    assert_eq!(calc.value(at(1, 4)), Value::Error(ErrorKind::Unsupported));
    assert_eq!(calc.value(at(1, 5)), Value::Number(0.0));
    let amounts = Reference { range: Range::new(0, (1, 2), (5, 2)), name: Some("Amounts".into()) };
    assert!(calc.precedents(at(1, 4)).references.contains(&amounts));
}

#[test]
fn a_name_does_not_see_the_variables_around_it() {
    let names = vec![
        name("Total", "=qty*2", None),
        name("Times", "=LAMBDA(x,x*k)", None),
        name("Calls", "=f(2)", None),
        name("Own", "=LET(a,2,b,a*3,f,LAMBDA(z,z+b),f(a))", None),
        name("Down", "=LAMBDA(n,IF(n<2,1,n*Down(n-1)))", None),
        name("Note", "=\"see [@ops]\"", None),
        name("Hidden", "=IFERROR(CUBEVALUE(1),0)", None),
        name("Itself", "=LET(Itself,4,Itself+1)", None),
        name("Deep", &format!("=qty{}", "+1".repeat(4000)), None),
    ];
    let formulas = [
        "=LET(qty,3,Total)",
        "=LET(k,3,Times(2))",
        "=LET(f,LAMBDA(x,x),Calls)",
        "=LET(b,100,Own+b)",
        "=LET(Times,LAMBDA(x,x+1),Times(1))",
        "=Down(5)",
        "=Note",
        "=LET(Hidden,4,Hidden+1)",
        "=Itself",
        "=Deep",
    ];
    let calc = with_names(names, &formulas);
    for row in 1..=3 {
        assert_eq!(calc.value(at(row, 1)), Value::Error(ErrorKind::Name), "{row}");
    }
    assert_eq!(calc.value(at(4, 1)), Value::Number(108.0));
    assert_eq!(calc.value(at(5, 1)), Value::Number(2.0));
    assert_eq!(calc.value(at(6, 1)), Value::Error(ErrorKind::Unsupported));
    assert_eq!(calc.value(at(7, 1)), Value::Text("see [@ops]".into()));
    assert_eq!(calc.value(at(8, 1)), Value::Number(5.0));
    assert_eq!(calc.precedents(at(8, 1)), Precedents::default());
    assert_eq!(calc.value(at(9, 1)), Value::Number(5.0));
    assert_eq!(calc.value(at(10, 1)), Value::Error(ErrorKind::Unsupported));
}

#[test]
fn a_large_workbook_of_awkward_names_and_formulas_loads_in_time() {
    let start = std::time::Instant::now();
    // Names that multiply, a long chain of them, and many that stand alone.
    let mut names = vec![name("W_0", "=1", None), name("C_0", "=1", None)];
    for n in 1..17 {
        let all = vec![format!("W_{}", n - 1); 6].join("+");
        names.push(name(&format!("W_{n}"), &all, None));
    }
    names.extend((1..3000).rev().map(|n| name(&format!("C_{n}"), &format!("=C_{}", n - 1), None)));
    names.extend((0..3000).map(|n| name(&format!("Alone_{n}"), "=1", None)));
    names.push(name("Wide", &format!("=SUM({})", vec!["1"; 1600].join(",")), None));
    let mut cells = vec![
        (1, 1, input("=W_16")),
        (2, 1, input("=C_2999")),
        (3, 1, Input::Formula(format!("=SUM({})", vec!["Wide"; 1200].join(",")))),
    ];
    // Formulas that IronCalc's text for them does not keep, all different.
    cells.extend((1..5000).map(|n| (n, 2, Input::Formula(format!("=(2&{n})*2")))));
    let calc = ready(&Workbook { names, ..one_sheet(cells) });
    assert_eq!(calc.value(A1), Value::Error(ErrorKind::Unsupported));
    assert_eq!(calc.value(at(2, 1)), Value::Number(1.0));
    assert_eq!(calc.value(at(3, 1)), Value::Error(ErrorKind::Unsupported));
    assert_eq!(calc.value(at(7, 2)), Value::Number(54.0));
    assert_eq!(calc.fork().unwrap().value(at(7, 2)), Value::Number(54.0));
    // Any of these took minutes when the work grew with the square of the size.
    assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
}

#[test]
fn a_failure_is_found_on_a_sheet_of_any_name() {
    for title in ["Ünï", "A!B", "it's", "1 2"] {
        let book = Workbook {
            sheets: vec![sheet(title, vec![(1, 1, input("=LEN(1,2)"))])],
            ..Workbook::default()
        };
        assert_eq!(ready(&book).failed().len(), 1, "{title}");
    }
}

#[test]
fn what_follows_a_formula_is_not_ignored() {
    for formula in ["=1 2", "=1)", "=1)+(2", "=SUM(1,2) x", "=(1", "=1;2"] {
        assert_eq!(alone(formula), Value::Error(ErrorKind::Unreadable), "{formula}");
    }
    assert_eq!(alone("= ( 1 + 2 ) * 3 "), Value::Number(9.0));
}

#[test]
fn a_formula_too_large_to_run_is_refused_not_fatal() {
    // A thread has 2 MB of stack unless told otherwise. Without optimization every call takes several
    // times as much.
    let stack = if cfg!(debug_assertions) { 8 << 20 } else { 2 << 20 };
    let work = || {
        for between in ["+", "-", "*", "/", "^", "&", "=", "<"] {
            let chain = |n: usize| format!("={}", vec!["1"; n].join(between));
            assert_eq!(alone(&chain(2_700)), Value::Error(ErrorKind::Unsupported), "{between}");
            assert_ne!(alone(&chain(250)), Value::Error(ErrorKind::Unsupported), "{between}");
        }
        let nested = |open: &str, n: usize| format!("={}1{}", open.repeat(n), ")".repeat(n));
        for open in ["(", "ABS(", "-(", "SUM(1,", "IF(1,", "1+("] {
            assert_eq!(alone(&nested(open, 1000)), Value::Error(ErrorKind::Unreadable), "{open}");
            assert_ne!(alone(&nested(open, 60)), Value::Error(ErrorKind::Unreadable), "{open}");
        }
        for (before, after) in
            [("-", ""), ("+", ""), ("@", ""), ("", "%"), ("", "#"), ("", "()"), ("", ":B1")]
        {
            let formula = format!("={}B1{}", before.repeat(4000), after.repeat(4000));
            assert!(matches!(alone(&formula), Value::Error(_)), "{before}{after}");
        }
        assert_eq!(
            alone(&format!("=\"{}\"", "x".repeat(9000))),
            Value::Error(ErrorKind::Unreadable)
        );
        // Names can double at each step.
        let mut names = vec![name("N0", "=1", None)];
        names.extend((1..40).map(|n| name(&format!("N{n}"), &format!("=N{0}+N{0}", n - 1), None)));
        let mut book = one_sheet(vec![(1, 1, input("=N_9")), (2, 1, input("=N_39"))]);
        for name in &mut names {
            name.name = name.name.replace('N', "N_");
            name.refers_to = name.refers_to.replace('N', "N_");
        }
        book.names = names;
        let calc = ready(&book);
        assert_eq!(calc.value(A1), Value::Number(512.0));
        assert_eq!(calc.value(at(2, 1)), Value::Error(ErrorKind::Unsupported));
    };
    std::thread::Builder::new().stack_size(stack).spawn(work).unwrap().join().unwrap();
}

#[test]
fn a_cell_given_twice_holds_the_last() {
    let calc = ready(&one_sheet(vec![(1, 1, input("=CUBEVALUE(1)")), (1, 1, Input::Number(3.0))]));
    assert_eq!((calc.value(A1), calc.failed()), (Value::Number(3.0), vec![]));
}

#[test]
fn a_copy_calculates_the_same() {
    let formulas =
        ["=1.2345678901234567", "=(2&3)*2", "=2&3*2", "=(2+3)%", "=2+3%", "=(-2)^2", "=\"a\"\"b\""];
    let mut book =
        one_sheet((1..).zip(formulas).map(|(row, f)| (row, 1, Input::formula(f))).collect());
    book.names = vec![name("Rate", "=(1&0)*3", None)];
    book.sheets[0].cells.push((1, 2, input("=Rate+1")));
    let calc = ready(&book);
    assert_eq!(calc.value(A1), Value::Number(1.2345678901234567));
    assert_eq!(calc.value(at(2, 1)), Value::Number(46.0));
    assert_eq!(calc.value(at(3, 1)), Value::Text("26".into()));
    assert_eq!(calc.value(at(4, 1)), Value::Number(0.05));
    assert_eq!(calc.value(at(6, 1)), Value::Number(4.0));
    assert_eq!(calc.value(at(1, 2)), Value::Number(31.0));
    let mut copy = calc.fork().unwrap().fork().unwrap();
    assert_eq!(copy.recalculate().unwrap().changed, []);
    copy.set_cells(&[edit(at(9, 1), input("=(2&3)*2"))]).unwrap();
    copy.recalculate().unwrap();
    assert_eq!(copy.value(at(9, 1)), Value::Number(46.0));
}

#[test]
fn a_range_off_the_sheet_is_empty() {
    let calc = ready(&one_sheet(vec![(1, 1, Input::Number(1.0))]));
    let far = Range { sheet: 0, top: u32::MAX - 1, left: 1, bottom: u32::MAX, right: 2 };
    assert!(calc.read(far).is_empty());
    let all = Range { sheet: 0, top: 0, left: 0, bottom: u32::MAX, right: u32::MAX };
    assert_eq!(calc.read(all).len(), 1);
}

#[test]
fn tables_answer_structured_references() {
    let rows = [("North", 10.0), ("South", 32.0)];
    let mut cells = vec![(1, 1, input("Region")), (1, 2, input("Amount")), (1, 3, input("Share"))];
    for (i, (region, amount)) in rows.iter().enumerate() {
        let row = i as u32 + 2;
        cells.push((row, 1, input(region)));
        cells.push((row, 2, Input::Number(*amount)));
        cells.push((row, 3, input("=Sales[[#This Row],[Amount]]/SUM(Sales[Amount])")));
    }
    // The short forms, in a table and beside it.
    cells.push((2, 5, input("=Sales[@Amount]*2")));
    cells.push((3, 5, input("=SUM(Sales[@[Amount]:[share]])")));
    cells.push((2, 6, input("=COLUMNS(Sales[@])")));
    cells.push((2, 4, input("=[@Amount]+[@[amount]]+SUM([Amount])")));
    cells.push((6, 1, input("=SUM(Sales[Amount])")));
    cells.push((7, 1, input("=ROWS(Sales)")));
    let mut book = one_sheet(cells);
    book.tables.push(Table {
        name: "Sales".into(),
        range: Range::new(0, (1, 1), (3, 4)),
        columns: ["Region", "Amount", "Share", "More"].map(String::from).to_vec(),
        header_row: true,
        totals_row: false,
    });
    let calc = ready(&book);
    assert_eq!(calc.value(at(6, 1)), Value::Number(42.0));
    assert_eq!(calc.value(at(3, 3)), Value::Number(32.0 / 42.0));
    assert_eq!(calc.value(at(2, 5)), Value::Number(20.0));
    assert_eq!(calc.value(at(3, 5)), Value::Number(32.0 + 32.0 / 42.0));
    assert_eq!(calc.value(at(2, 4)), Value::Number(62.0));
    assert_eq!(calc.value(at(2, 6)), Value::Number(4.0));
    assert_eq!(calc.value(at(7, 1)), Value::Error(ErrorKind::Unsupported));
    let amounts = Range::new(0, (2, 2), (3, 2));
    assert_eq!(calc.precedents(at(6, 1)).references[0].range, amounts);

    book.tables[0].columns.pop();
    assert!(Calc::load(&book).err().unwrap().0.contains("names 3 columns"));
}

#[test]
fn the_graph_follows_ranges() {
    let mut calc = ready(&one_sheet(vec![
        (1, 1, Input::Number(1.0)),
        (1, 2, input("=A1+A1+$A$1")),
        (1, 3, input("=SUM(A:A)")),
        (1, 4, input("=SUM(A1:CZ3)")),
        (1, 5, input("=OFFSET(A1,1,0)")),
        (1, 6, input("=B1")),
    ]));
    assert_eq!(calc.precedents(at(1, 2)).references.len(), 1);
    assert!(!calc.precedents(at(1, 2)).dynamic);
    assert!(calc.precedents(at(1, 5)).dynamic);
    assert_eq!(calc.precedents(A1), Precedents::default());
    let whole = calc.precedents(at(1, 3)).references[0].range;
    assert_eq!((whole.top, whole.bottom), (1, LAST_ROW));
    assert_eq!(calc.dependents(A1), [at(1, 2), at(1, 3), at(1, 4), at(1, 5)]);
    assert_eq!(calc.dependents(at(900_000, 1)), [at(1, 3)]);
    // An edit moves the graph.
    calc.set_cells(&[edit(at(1, 6), input("=A1"))]).unwrap();
    assert!(calc.dependents(A1).contains(&at(1, 6)));
    assert_eq!(calc.dependents(at(1, 2)), [at(1, 4)]);
}

#[test]
fn copies_are_independent() {
    let mut calc = ready(&one_sheet(vec![
        (1, 1, Input::Number(1.0)),
        (1, 2, input("=A1*10")),
        (1, 3, input("=SEQUENCE(A1)")),
    ]));
    let preview = calc.preview(&[edit(A1, Input::Number(2.0))]).unwrap();
    let cells: Vec<Cell> = preview.changed.iter().map(|c| c.cell).collect();
    assert_eq!(cells, [A1, at(1, 2), at(2, 3)]);
    assert_eq!(calc.value(at(1, 2)), Value::Number(10.0));

    // Edits still waiting for a recalculation belong to the base of a preview, not to its changes.
    calc.set_cells(&[edit(A1, Input::Number(5.0))]).unwrap();
    let preview = calc.preview(&[edit(at(1, 5), Input::Number(1.0))]).unwrap();
    assert_eq!(preview.changed.len(), 1);

    fn moves_between_threads<T: Send>(_: &T) {}
    let copy = calc.fork().unwrap();
    moves_between_threads(&copy);
    let value = std::thread::spawn(move || {
        let mut copy = copy;
        copy.recalculate().unwrap();
        copy.value(at(1, 2))
    });
    assert_eq!(value.join().unwrap(), Value::Number(50.0));
}

#[test]
fn a_long_chain_does_not_overflow_the_stack() {
    let mut cells = vec![(1, 1, Input::Number(1.0))];
    // From the bottom up, so that the first formula met needs all the others.
    cells.extend((1..5000).map(|row| (row, 2, Input::formula(format!("=B{}+1", row + 1)))));
    cells.push((5000, 2, input("=A1")));
    let calc = ready(&one_sheet(cells));
    assert_eq!(calc.value(at(1, 2)), Value::Number(5000.0));
}

#[test]
fn a_workbook_that_makes_no_sense_is_refused() {
    let refused = |book: Workbook| Calc::load(&book).err().expect("refused").0;
    assert!(refused(Workbook::default()).contains("needs a sheet"));
    let twice = vec![sheet("A", vec![]), sheet("a", vec![])];
    assert!(refused(Workbook { sheets: twice, ..Workbook::default() }).contains("already exists"));
    let mut book = one_sheet(vec![]);
    book.timezone = Some("Mars/Base".into());
    assert!(refused(book).contains("timezone"));
    let mut book = one_sheet(vec![]);
    book.names = vec![name("Rate", "1", None), name("RATE", "2", None)];
    assert!(refused(book).contains("defined twice"));
}

#[test]
fn approximate_lookups_skip_what_excel_skips() {
    let data = vec![
        (1, 1, Input::Number(2.0)),
        (2, 1, Input::Number(5.0)),
        (3, 1, Input::Number(9.0)),
        (1, 2, Input::Number(20.0)),
        (2, 2, Input::Number(50.0)),
        (3, 2, Input::Number(90.0)),
        (1, 4, input("b")),
        (2, 4, input("d")),
        (1, 7, Input::Number(1.0)),
        (2, 7, Input::Number(4.0)),
        (3, 7, Input::Number(4.0)),
        (4, 7, Input::Number(8.0)),
        (1, 8, Input::Number(8.0)),
        (2, 8, Input::Number(9.0)),
        (3, 8, Input::Number(3.0)),
        (1, 10, Input::Number(5.0)),
        (2, 10, Input::Number(4.0)),
        (3, 10, Input::Number(4.0)),
    ];
    let number = Value::Number;
    let na = Value::Error(ErrorKind::Na);
    let cases = [
        ("=MATCH(99,D!A:A)", number(3.0)),
        ("=MATCH(1,D!A1:A8,1)", na.clone()),
        ("=MATCH(\"c\",D!D:D)", number(1.0)),
        ("=MATCH(3,{5;4;4;2;\"x\"},-1)", number(3.0)),
        ("=MATCH(-1,D!A1:A8,-1)", number(3.0)),
        ("=MATCH(5,D!A1:A8,D!B9)", number(2.0)),
        ("=MATCH(D!A9,D!A1:A8)", na.clone()),
        // The same with a key from a cell, which takes another path.
        ("=MATCH(D!A2,D!A1:A8)", number(2.0)),
        ("=MATCH(D!A2-3,D!A1:A8)", number(1.0)),
        ("=MATCH(D!A2-4,D!A1:A8)", na.clone()),
        ("=MATCH(D!A2-4,D!J1:J8,-1)", number(3.0)),
        ("=MATCH(D!A2&\"\",D!A1:D8)", Value::Error(ErrorKind::Value)),
        ("=MATCH(D!A2&\"\",D!A1:A8)", na.clone()),
        ("=MATCH(D!D1,D!D1:D8)", number(1.0)),
        ("=MATCH(D!D1&\"z\",D!D:D)", number(1.0)),
        ("=MATCH(D!A2+1,D!G1:G6)", number(3.0)),
        ("=VLOOKUP(D!A2+1,D!A:B,2)", number(50.0)),
        ("=HLOOKUP(D!A2,D!A1:B2,2)", number(5.0)),
        ("=MATCH(9.9E+307,D!H1:H4)", number(3.0)),
        ("=LOOKUP(2,1/(D!A1:A8>4),D!B1:B8)", number(90.0)),
        ("=LOOKUP(2,{1,2,3;4,5,6})", number(5.0)),
        ("=LOOKUP(5,D!A1:B8)", number(50.0)),
        ("=VLOOKUP(6,D!A:B,2)", number(50.0)),
        ("=VLOOKUP(5,D!A:B,2,D!A1=2)", number(50.0)),
        ("=VLOOKUP(6,D!A:B,2,D!A1=3)", na.clone()),
        ("=VLOOKUP(6,D!A:B,3)", Value::Error(ErrorKind::Ref)),
        ("=VLOOKUP(6,D!A:B,0)", Value::Error(ErrorKind::Value)),
        ("=IFERROR(VLOOKUP(1,D!A:B,2),7)", number(7.0)),
        ("=HLOOKUP(2,D!A:B,3000)", number(0.0)),
        ("=LET(calc_v,D!A1:A5,in_0,6,MATCH(in_0,calc_v))", number(2.0)),
        ("=MAX(D!A:A)+COUNTIF(D!A1,2)", number(10.0)),
    ];
    let cells = (1..).zip(&cases).map(|(row, (f, _))| (row, 1, Input::formula(*f))).collect();
    let sheets = vec![sheet("Model", cells), sheet("D", data)];
    let calc = ready(&Workbook { sheets, ..Workbook::default() });
    for (row, (formula, want)) in (1..).zip(&cases) {
        assert_eq!(calc.value(at(row, 1)), *want, "{formula}");
    }
    // The graph follows the formula as written, whole column and all.
    let reads = calc.precedents(at(1, 1)).references;
    assert_eq!(reads[0].range, Range::new(1, (1, 1), (LAST_ROW, 1)));
}

#[test]
fn lookups_in_lookups_stay_small() {
    let nested = |open: &str, close: &str, n: usize| {
        input(&format!("={}A2{}", open.repeat(n), close.repeat(n)))
    };
    let mut book = one_sheet(vec![
        (1, 1, Input::Number(1.0)),
        (2, 1, Input::Number(2.0)),
        (1, 2, nested("MATCH(", ",A1:A2)", 25)),
        (2, 2, nested("SECOND(", "/86400)", 25)),
        (3, 2, nested("MATCH(", ",A1:A2,A1)", 12)),
        (4, 2, nested("LOOKUP(", ",A1:A2*1)", 12)),
        (5, 2, nested("VLOOKUP(", ",A1:A2,1,A1)", 12)),
        (6, 2, nested("MATCH(", ",A1:A2)", 60)),
    ]);
    // Names like those the rewritten formulas use inside.
    book.names = ["in_0", "our_v", "calc_v"].map(|n| name(n, "=1", None)).to_vec();
    let calc = ready(&book);
    for row in 1..=6 {
        assert_eq!(calc.value(at(row, 2)), Value::Number(2.0), "row {row}");
    }
}

#[test]
fn errors_can_be_written_in_a_formula() {
    for (code, kind) in [
        ("#REF!", ErrorKind::Ref),
        ("#VALUE!", ErrorKind::Value),
        ("#DIV/0!", ErrorKind::Div0),
        ("#NUM!", ErrorKind::Num),
        ("#NULL!", ErrorKind::Null),
        ("#N/A", ErrorKind::Na),
        ("#NAME?", ErrorKind::Name),
    ] {
        assert_eq!(alone(&format!("=IFERROR({code},7)+Model!B1")), Value::Number(7.0), "{code}");
        assert_eq!(alone(&format!("=IF(Model!B1=0,{code},1)")), Value::Error(kind), "{code}");
    }
    assert_eq!(alone("=IFERROR(Model!#REF!,7)"), Value::Number(7.0));
    // Quotes added around the names of sheets do not count towards the length.
    let long = format!("=SUM({})", vec!["Model!B1"; 900].join(","));
    assert_eq!(alone(&long), Value::Number(0.0));
}

#[test]
fn whole_columns_grow_with_the_sheet() {
    let mut calc = ready(&one_sheet(vec![
        (1, 1, Input::Number(1.0)),
        (1, 2, input("=MAX(A:A)")),
        (1, 3, input("=MATCH(\"end\",A:A,0)")),
        (1, 5, Input::Number(3.0)),
        (1, 6, input("=SEQUENCE(E1)")),
        (1, 7, input("=MAX(F:F)")),
    ]));
    assert_eq!(calc.value(at(1, 2)), Value::Number(1.0));
    let edits =
        [edit(at(5000, 1), Input::Number(7.0)), edit(at(LAST_ROW, 1), Input::Text("end".into()))];
    let preview = calc.preview(&edits).unwrap();
    assert!(preview.changed.iter().any(|c| c.after == Value::Number(7.0) && c.cell == at(1, 2)));
    calc.set_cells(&[edits[0].clone(), edit(at(1, 5), Input::Number(20_000.0))]).unwrap();
    calc.recalculate().unwrap();
    assert_eq!(calc.value(at(1, 2)), Value::Number(7.0));
    assert_eq!(calc.value(at(1, 3)), Value::Error(ErrorKind::Na));
    // An array that spills past the rows in use is seen too.
    assert_eq!(calc.value(at(1, 7)), Value::Number(20_000.0));
    calc.set_cells(&[edits[1].clone()]).unwrap();
    calc.recalculate().unwrap();
    assert_eq!(calc.value(at(1, 3)), Value::Number(f64::from(LAST_ROW)));
}

#[test]
fn a_function_of_one_value_runs_for_each_of_many() {
    let data = vec![
        (1, 1, Input::Number(1.26)),
        (2, 1, Input::Number(2.34)),
        (4, 1, Input::Error(ErrorKind::Na)),
    ];
    let cases = [
        ("=SUM(--ISBLANK(D!A1:A4))", 1.0),
        ("=SUM(--ISERROR(D!A1:A4))", 1.0),
        ("=SUMPRODUCT(ROUND(D!A1:A2,1)*(D!A1:A2>2))", 2.3),
        ("=LET(x,D!A1:A2,SUM(ROUND(x,1)))", 3.6),
        ("=SUM(BYCOL(D!A1:A2,LAMBDA(c,SUM(ROUND(c,1)))))", 3.6),
        ("=SUM(MAP(D!A1:A2,LAMBDA(c,ROUND(c,1))))", 3.6),
        ("=LET(f,LAMBDA(x,SUM(x)),f(D!A1:A2))", 3.6),
        ("=SUM(ROUND(ROUND(D!A1:A2,1),D!B1:B2))", 3.0),
        ("=SUM(ROUND(INDIRECT(\"D!A1:A2\"),1))", 3.6),
        ("=ROUND(INDEX(D!A1:A2,2),1)", 2.3),
        ("=SUM(SWITCH(D!A1:A2,1.26,10,20))", 30.0),
        ("=SECOND(0.3001)+SECOND(\"12:00:05\")", 14.0),
        ("=SUM(Tenths)", 3.6),
        ("=SUM(ROUND(LET(x,D!A1:A2,x),0))", 3.0),
        ("=SUM(ROUND(LET(x,D!A1:A2,x*2),0))", 8.0),
        ("=LET(f,LAMBDA(x,x),SUM(ROUND(f(D!A1:A2),0)))", 3.0),
        ("=LET(f,LAMBDA(n,SEQUENCE(n)),SUM(ROUND(f(3)/2,0)))", 4.0),
        ("=LET(f,LAMBDA(x,ROUND(SUM(x),0)),f(D!A1:A2))", 4.0),
        // Of different sizes: a single row, column or value is repeated.
        ("=SUM(ROUND(D!A1:A2,{0,1}))", 6.6),
        ("=SUM(ROUND(D!A1:B2,D!B1:C1))", 3.0),
        ("=SUM(ROUND(D!A1:A2,FILTER(D!A1:A2,D!A1:A2<1.5)))", 3.6),
        ("=SUM(ROUND(D!A1:A2*1,D!B1:B2*1))", 3.0),
        ("=SUM(IFNA(ROUND({1.26;2.34;3.45},{1;1}),0))", 3.6),
        ("=NETWORKDAYS(45000,45020,D!A1:A2)", 15.0),
        ("=SUMPRODUCT((ISOWEEKNUM(D!A1:A2+45000)=11)*1)", 2.0),
    ];
    let refused = [
        "=SUM(VLOOKUP(D!A1:A2,D!A1:B2,1,FALSE))",
        "=SUM(INDEX(D!A1:A2,{1,2}))",
        "=SUM(EDATE(D!A1:A2,1))",
        "=LET(f,LAMBDA(x,ROUND(x,1)),SUM(f(D!A1:A2)))",
        "=LET(f,LAMBDA(x,ROUND(IF(1,x),0)),SUM(f(D!A1:A2)))",
        "=LET(f,LAMBDA(x,ROUND(x*2,0)),SUM(f(D!A1:A2)))",
        "=COUNTA(Model:D!A1)",
        "=COUNTA('Model:D'!A1)",
    ];
    let formulas = cases.iter().map(|(f, _)| *f).chain(refused);
    // Not in the rows of the data: IronCalc alone would look across from the formula's own.
    let cells = (20..).zip(formulas).map(|(row, f)| (row, 3, Input::formula(f))).collect();
    let calc = ready(&Workbook {
        sheets: vec![sheet("Model", cells), sheet("D", data)],
        names: vec![name("Tenths", "=ROUND(D!$A$1:$A$2,1)", None)],
        ..Workbook::default()
    });
    for (row, (formula, want)) in (20..).zip(cases) {
        let value = calc.value(at(row, 3));
        let Value::Number(n) = value else { panic!("{formula} gave {value:?}") };
        assert!((n - want).abs() < 1e-12, "{formula} gave {n}");
    }
    for (row, formula) in (20 + cases.len() as u32..).zip(refused) {
        assert_eq!(calc.value(at(row, 3)), Value::Error(ErrorKind::Unsupported), "{formula}");
    }
}

#[test]
fn a_circle_reaches_what_depends_on_it() {
    let mut calc = ready(&one_sheet(vec![
        (1, 1, input("=B1+1")),
        (1, 2, input("=A1+1")),
        (1, 3, input("=A1*2")),
        (1, 4, input("=IFERROR(C1,0)")),
        (1, 5, input("=COUNT(A1:B1)")),
        (1, 6, input("=F1")),
        (1, 7, input("=1")),
    ]));
    for col in 1..=6 {
        assert_eq!(calc.value(at(1, col)), Value::Error(ErrorKind::Circular), "{col}");
    }
    assert_eq!(calc.value(at(1, 7)), Value::Number(1.0));
    let failed: Vec<Cell> = calc.failed().iter().map(|f| f.cell).collect();
    assert_eq!(failed, [A1, at(1, 2), at(1, 6)]);
    calc.set_cells(&[edit(A1, Input::Number(1.0)), edit(at(1, 6), Input::Blank)]).unwrap();
    assert_eq!(calc.recalculate().unwrap().failed, []);
    assert_eq!(calc.value(at(1, 5)), Value::Number(2.0));
}

#[test]
fn names_are_taken_in_any_case() {
    let mut book = one_sheet(vec![
        (1, 1, input("One")),
        (1, 2, input("It's #1")),
        (2, 1, Input::Number(4.0)),
        (2, 2, Input::Number(5.0)),
        (1, 4, input("=mODEL!A2")),
        (2, 4, input("=SUM('model'!a2:b2)")),
        (3, 4, input("=SUM(sales[ONE])")),
        (4, 4, input("=SUM(SALES[it''s '#1])")),
        (5, 4, input("=SUM(Sales[[#Data],[one]:[IT''S '#1]])")),
        (6, 4, input("=\"mODEL!A2 sales[ONE]\"")),
        (7, 4, input("=RATE_")),
        (8, 4, input("=SUM('ünï x'!A1)+SUM(OTHER!A1)")),
    ]);
    book.sheets.push(sheet("Ünï X", vec![(1, 1, Input::Number(2.0))]));
    book.sheets.push(sheet("Other", vec![(1, 1, Input::Number(3.0))]));
    book.names = vec![name("Rate_", "=model!$A$2", None)];
    let table = Table {
        name: "Sales".into(),
        range: Range::new(0, (1, 1), (2, 2)),
        columns: vec!["One".into(), "It's #1".into()],
        header_row: true,
        totals_row: false,
    };
    book.tables = vec![table];
    let calc = ready(&book);
    assert_eq!(calc.failed(), []);
    for (row, want) in [(1, 4.0), (2, 9.0), (3, 4.0), (4, 5.0), (5, 9.0), (7, 4.0), (8, 5.0)] {
        assert_eq!(calc.value(at(row, 4)), Value::Number(want), "row {row}");
    }
    assert_eq!(calc.value(at(6, 4)), Value::Text("mODEL!A2 sales[ONE]".into()));

    book.tables[0].range.bottom = 1;
    assert!(Calc::load(&book).err().unwrap().0.contains("no rows of data"));
}

#[test]
fn aggregates_take_computed_arrays() {
    let mut cells: Vec<_> =
        [2.0, 5.0, 9.0].into_iter().zip(1..).map(|(n, row)| (row, 1, Input::Number(n))).collect();
    cells.extend([(4, 1, input("x")), (5, 1, Input::Bool(true))]);
    let cases = [
        ("=COUNT({2;5;9})", Value::Number(3.0)),
        ("=COUNT({5})", Value::Number(1.0)),
        ("=COUNT(A1:A3*1)", Value::Number(3.0)),
        ("=COUNT(IF(A1:A3>2,A1:A3))", Value::Number(2.0)),
        ("=COUNT(1/(A1:A3>2))", Value::Number(2.0)),
        ("=COUNT(A1:A5,{1,\"x\"},\"5\",TRUE)", Value::Number(6.0)),
        ("=COUNT(IF(TRUE,A1:A5))", Value::Number(3.0)),
        ("=NPV(1,{2;4})", Value::Number(2.0)),
        ("=NPV(1,2,A4:A6,{\"x\",4},8)", Value::Number(3.0)),
        ("=NPV(1,1/{1,0})", Value::Error(ErrorKind::Div0)),
        ("=PRODUCT(1+A1:A3)", Value::Number(180.0)),
        ("=PRODUCT(IF(A1:A3>99,A1:A3))", Value::Number(0.0)),
        ("=PRODUCT(A5:A7,{\"x\",3})", Value::Number(3.0)),
        ("=PRODUCT(C1:C2,{2,3})", Value::Number(6.0)),
        ("=PRODUCT(C1,{2,3})", Value::Number(6.0)),
        ("=PRODUCT(OFFSET(C1,0,0,2,1),A1:A2)", Value::Number(10.0)),
        ("=LET(x,C1:C3,PRODUCT(x))", Value::Number(0.0)),
        ("=NPV(1,C1,{2,4})", Value::Number(2.0)),
        ("=NPV(0,OFFSET(C1,0,0,3,1),A1:A2)", Value::Number(7.0)),
        ("=TEXTJOIN(\",\",TRUE,IF(A1:A3>99,A1:A3,\"\"),\"z\")", Value::Text("z".into())),
        ("=TEXTJOIN(\",\",TRUE,OFFSET(C1,0,0,3,1),\"z\")", Value::Text("z".into())),
        ("=CONCAT(\"a\",{1;2},A4)", Value::Text("a12x".into())),
        ("=TEXTJOIN(\",\",TRUE,IF(A1:A3>2,A1:A3,\"\"),\"z\")", Value::Text("5,9,z".into())),
        ("=TEXTJOIN(\",\",FALSE,{\"\",\"a\",\"\"},\"z\")", Value::Text(",a,,z".into())),
        ("=SECOND(-0.0000001)", Value::Error(ErrorKind::Num)),
    ];
    let formulas = cases.iter().zip(20..).map(|((f, _), row)| (row, 3, Input::formula(*f)));
    let calc = ready(&one_sheet(cells.into_iter().chain(formulas).collect()));
    for ((formula, want), row) in cases.iter().zip(20..) {
        assert_eq!(calc.value(at(row, 3)), *want, "{formula}");
    }
}

#[test]
fn text_written_beside_a_computed_array_is_refused() {
    assert_eq!(alone("=PRODUCT(\"2\",{3})"), Value::Error(ErrorKind::Unsupported));
}

#[test]
fn lookups_take_arrays_wider_answers_and_single_cells() {
    let rows = [(2.0, 1.0, 10.0), (5.0, 3.0, 30.0), (9.0, 4.0, 40.0)];
    let cells = rows.into_iter().zip(1..).flat_map(|((a, b, c), row)| {
        [(row, 1, Input::Number(a)), (row, 2, Input::Number(b)), (row, 3, Input::Number(c))]
    });
    let number = Value::Number;
    let error = Value::Error;
    let cases = [
        ("=XLOOKUP(1,(A1:A3=5)*(B1:B3=3),C1:C3)", number(30.0)),
        ("=XLOOKUP(1,(A1:A3=5)*(B1:B3=4),C1:C3)", error(ErrorKind::Na)),
        ("=XLOOKUP(1,(A1:A3=5)*(B1:B3=4),C1:C3,7)", number(7.0)),
        ("=XLOOKUP(6,A1:A3,B1:B3*2,,-1)", number(6.0)),
        ("=XLOOKUP(5,{2,5},{1,2;3,4})", number(2.0)),
        ("=SUM(XLOOKUP(5,A1:A3,B1:C3))", number(33.0)),
        ("=SUM(ROUND(XLOOKUP(5,A1:A3,B1:C3),0))", number(33.0)),
        ("=XLOOKUP(5,A1:A3,B1:B2)", error(ErrorKind::Value)),
        ("=XLOOKUP(1/0,A1:A3,B1:C3,7)", error(ErrorKind::Div0)),
        ("=XLOOKUP(5,A2,B2)", number(3.0)),
        ("=XLOOKUP(6,A2,B2,7)", number(7.0)),
        ("=VLOOKUP(5,A2,1,FALSE)", number(5.0)),
        ("=VLOOKUP(6,A2,1)", number(5.0)),
        ("=VLOOKUP(6,A2,2)", error(ErrorKind::Ref)),
        ("=VLOOKUP(1/0,A2,1)", error(ErrorKind::Div0)),
        ("=VLOOKUP(6,A2:C2,3)", number(30.0)),
        ("=HLOOKUP(6,A2:A3,2)", number(9.0)),
        ("=HLOOKUP(5,5,1)", error(ErrorKind::Na)),
        ("=MATCH(5,A2,0)", number(1.0)),
        ("=MATCH(6,A2)", number(1.0)),
        ("=MATCH(6,A2,-1)", error(ErrorKind::Na)),
        ("=LOOKUP(6,A2)", number(5.0)),
        ("=LOOKUP(6,A2,B2)", number(3.0)),
        ("=LOOKUP(1/0,A2)", error(ErrorKind::Div0)),
        ("=XLOOKUP(5,A2,B2:B3)", error(ErrorKind::Value)),
        ("=INDEX(C1:C3,XLOOKUP(1,(A1:A3=5)*(B1:B3=3),B1:B3))", number(40.0)),
        ("=EDATE(LET(r,A1:A3,XLOOKUP(5,r,C1:C3)),1)", number(60.0)),
        // A blank cell is not 0.
        ("=XLOOKUP(0,A4,A1,7)", number(7.0)),
        ("=XLOOKUP(0,A1:A5,B1:B5,7)", number(7.0)),
        ("=XLOOKUP(1,A1:A5,B1:C5,7,-1)", number(7.0)),
        ("=XLOOKUP(A4,A1:A5,B1:B5,7)", number(0.0)),
        ("=XLOOKUP(\"?\",{\"a\",\"?\"},{1,2})", number(2.0)),
        ("=XMATCH(FALSE,A1:A5)", error(ErrorKind::Na)),
        ("=XMATCH(-1,A3:A6,1)", number(1.0)),
        ("=XMATCH(5,A:A)", number(2.0)),
        ("=VLOOKUP(0,A1:B5,2,FALSE)", error(ErrorKind::Na)),
        ("=VLOOKUP(0,A4,1,FALSE)", error(ErrorKind::Na)),
        ("=HLOOKUP(0,A1:F2,2,FALSE)", error(ErrorKind::Na)),
        ("=VLOOKUP(5,A1:B3,2,FALSE)", number(3.0)),
        ("=VLOOKUP(5,A1:B3,3,FALSE)", error(ErrorKind::Ref)),
        ("=VLOOKUP(7,A1:C3,9,FALSE)", error(ErrorKind::Ref)),
        ("=VLOOKUP(1,A1:C3,9)", error(ErrorKind::Ref)),
        ("=VLOOKUP(5,A2:C2,3,FALSE)", number(30.0)),
        ("=VLOOKUP(5,OFFSET(A2,0,0,1,3),3,FALSE)", number(30.0)),
        ("=HLOOKUP(5,A2:A3,2,FALSE)", number(9.0)),
        ("=VLOOKUP(5,A1:B3,0,FALSE)", error(ErrorKind::Value)),
    ];
    let formulas = cases.iter().zip(20..).map(|((f, _), row)| (row * 3, 5, Input::formula(*f)));
    let calc = ready(&one_sheet(cells.chain(formulas).collect()));
    for ((formula, want), row) in cases.iter().zip(20..) {
        assert_eq!(calc.value(at(row * 3, 5)), *want, "{formula}");
    }
}

#[test]
fn subtotals_leave_out_rows_that_do_not_show() {
    let column = |values: &[f64]| -> Vec<_> {
        values.iter().zip(2..).map(|(n, row)| (row, 1, Input::Number(*n))).collect()
    };
    let values = |hidden: &[u32], filtered: &[u32], formulas: &[&str]| -> Vec<Value> {
        let cells = column(&[4.0, 8.0, 1.0, 6.0]).into_iter();
        let formulas_at = formulas.iter().zip(20..).map(|(f, row)| (row, 3, Input::formula(*f)));
        let sheet = Sheet {
            name: "Model".into(),
            cells: cells.chain([(6, 1, input("=SUBTOTAL(9,A2:A3)"))]).chain(formulas_at).collect(),
            hidden_rows: hidden.to_vec(),
            filtered_rows: filtered.to_vec(),
        };
        let calc = ready(&Workbook { sheets: vec![sheet], ..Workbook::default() });
        (20..).take(formulas.len()).map(|row| calc.value(at(row, 3))).collect()
    };
    let formulas = [
        "=SUBTOTAL(9,A2:A6)",
        "=SUBTOTAL(109,A2:A6)",
        "=SUBTOTAL(102,A:A)",
        "=SUBTOTAL(110,A2:A5)",
        "=SUBTOTAL(101,A3,A5)",
        "=SUBTOTAL(101,A3)",
        "=SUBTOTAL(109,A3)",
        "=SUBTOTAL(109,OFFSET(A2,0,0,4,1))",
    ];
    let numbers = |numbers: &[f64]| numbers.iter().map(|n| Value::Number(*n)).collect::<Vec<_>>();
    assert_eq!(values(&[], &[], &formulas[..3]), numbers(&[19.0, 19.0, 4.0]));
    let mut want = numbers(&[19.0, 10.0, 2.0, 2.0, 6.0]);
    want.extend([Value::Error(ErrorKind::Div0), Value::Number(0.0)]);
    want.push(Value::Error(ErrorKind::Unsupported));
    assert_eq!(values(&[4, 3], &[], &formulas), want, "hidden by hand");
    want[0] = Value::Number(10.0);
    assert_eq!(values(&[], &[3, 4], &formulas), want, "by a filter");
    assert_eq!(values(&[3], &[4], &formulas[..2]), numbers(&[18.0, 10.0]), "by both");
    // Kinds up to 11 take the rows a person hid, so those are nothing to them. A kind from a cell can be
    // either.
    let others = [
        "=SUBTOTAL(9,OFFSET(A2,0,0,4,1))",
        "=SUBTOTAL(C23,A2:A5)",
        "=SUBTOTAL(C24,A2:A6)",
        "=9",
        "=109",
        "=SUBTOTAL(9,C20:C22,A2)",
        "=SUBTOTAL(\"9\",A2:A6)",
    ];
    let want = numbers(&[19.0, 19.0, 10.0, 9.0, 109.0, 4.0, 19.0]);
    assert_eq!(values(&[3, 4], &[], &others), want, "by hand, other kinds");
    let filtered = values(&[3], &[3, 4], &others);
    assert_eq!(filtered[1..3], numbers(&[10.0, 10.0]), "a kind from a cell, by both");
    // Rows outside its ranges are nothing to it, and its own row still shows that it is a circle.
    let kind = ["=SUBTOTAL(D9,A2:A3)", "=SUBTOTAL(9,C19:C22)+1"];
    let elsewhere = values(&[], &[4, 21], &kind);
    assert_eq!(elsewhere, [Value::Error(ErrorKind::Value), Value::Error(ErrorKind::Circular)]);
}

#[test]
fn a_running_subtotal_down_a_filtered_list_loads_in_time() {
    let running = |rows: u32| {
        let cells = (2..=rows).flat_map(|row| {
            let count = Input::Formula(format!("=SUBTOTAL(103,A$2:A{row})"));
            [(row, 1, input("x")), (row, 2, count)]
        });
        let sheet = Sheet {
            filtered_rows: (2..=rows).filter(|row| row % 2 == 1).collect(),
            ..sheet("Model", cells.collect())
        };
        let mut calc =
            Calc::load(&Workbook { sheets: vec![sheet], ..Workbook::default() }).unwrap();
        let failed = calc.recalculate().unwrap().failed.len();
        (failed, calc)
    };
    let (failed, calc) = running(400);
    assert_eq!((failed, calc.value(at(400, 2))), (0, Value::Number(200.0)));
    let (failed, mut calc) = running(2000);
    assert!(failed > 0);
    assert_eq!(calc.value(at(2000, 2)), Value::Error(ErrorKind::Unsupported));
    // The refused get their turn once others are gone.
    let gone: Vec<Edit> = (2..2000).map(|row| edit(at(row, 2), Input::Blank)).collect();
    calc.set_cells(&gone).unwrap();
    assert_eq!(calc.recalculate().unwrap().failed, []);
    assert_eq!(calc.value(at(2000, 2)), Value::Number(1000.0));
}

#[test]
fn criteria_mean_what_they_do_in_excel() {
    let column = [
        input("apple"),
        input("mango"),
        input("zebra"),
        Input::Number(7.0),
        Input::Bool(true),
        Input::Bool(false),
        Input::Blank,
        input("m"),
        Input::Error(ErrorKind::Na),
        Input::Number(0.05),
    ];
    let mut cells: Vec<_> = column.into_iter().zip(1..).map(|(v, row)| (row, 1, v)).collect();
    // One of each power of two, so that a sum says which cells were met.
    cells.extend((0..10).map(|n| (n + 1, 2, Input::Number(f64::from(1 << n)))));
    cells.extend([(1, 3, input("<>mango")), (2, 3, input("All"))]);
    let sums = [
        ("\"<>mango\"", 1021.0),
        ("\"<>M*\"", 893.0),
        ("\"<>7\"", 1015.0),
        ("\"<>#N/A\"", 767.0),
        ("\"<>\"", 959.0),
        ("\"<=mango\"", 131.0),
        ("\"<=M\"", 129.0),
        ("\">=mango\"", 6.0),
        ("\">=m\"", 134.0),
        ("\">m\"", 6.0),
        ("\">3%\"", 520.0),
        ("\"<=5%\"", 512.0),
        ("\"5%\"", 512.0),
        ("\">$5\"", 8.0),
        ("\"<TRUE\"", 32.0),
        ("\"<=TRUE\"", 48.0),
        ("\">=FALSE\"", 48.0),
        ("\">=TRUE\"", 16.0),
        ("\">FALSE\"", 16.0),
        ("\">TRUE\"", 0.0),
        ("\"mango\"", 2.0),
        ("C1", 1021.0),
        ("IF(C2=\"All\",\"<>All\",C2)", 1023.0),
        ("\">\"&A10*100&\"%\"", 8.0),
        ("A4", 8.0),
    ];
    let others = [
        ("=SUM(COUNTIF(A1:A10,{\"<>mango\",\"mango\"}))", Value::Number(10.0)),
        (
            "=SUMIFS(B1:B10,A1:A10,\"<>mango\",A1:A10,\"<>zebra\",B1:B10,\"<=5\")",
            Value::Number(1.0),
        ),
        ("=AVERAGEIF(A1:A10,\"<>mango\",B1:B10)", Value::Number(1021.0 / 9.0)),
        ("=AVERAGEIF(A1:A8,\"<>mango\")", Value::Number(7.0)),
        ("=AVERAGEIFS(B1:B10,A1:A10,\">TRUE\")", Value::Error(ErrorKind::Div0)),
        ("=MAXIFS(B1:B10,A1:A10,\"<>mango\")", Value::Number(512.0)),
        ("=MINIFS(B1:B10,A1:A10,\"<=5%\")", Value::Number(512.0)),
        ("=MINIFS(B2:B10,A2:A10,\"<>mango\")", Value::Number(4.0)),
        ("=MAXIFS(B1:B10,A1:A10,\">TRUE\")", Value::Number(0.0)),
        ("=SUMIFS(B1,A1,\"<>mango\")", Value::Number(1.0)),
        ("=SUMIF(A1:A10,\"<>mango\",B1)", Value::Number(1021.0)),
        ("=SUMIF(A1:A3,\"<>mango\",B1:B10)", Value::Number(5.0)),
        ("=SUMIF(A1:A5,\">0\",B2:B3)", Value::Number(16.0)),
        ("=AVERAGEIF(A1:A5,\">0\",B2)", Value::Number(16.0)),
        ("=SUMIF(A1:A3,\"<>mango\",OFFSET(B1,0,0,10,1))", Value::Number(5.0)),
        ("=COUNTIF(C1:C5,\"=\")", Value::Number(2.0)),
        ("=COUNTIF(C1:C5,\"\")", Value::Number(3.0)),
        ("=COUNTIF(C1:C5,\"<>\")", Value::Number(3.0)),
        ("=SUMIFS(B1:B5,C1:C5,\"=\",C1:C5,\"=\")", Value::Number(24.0)),
        ("=AVERAGEIF(C1:C5,\"=\",B1:B5)", Value::Number(12.0)),
        ("=MAXIFS(B1:B2,C4:C5,\"=\")", Value::Number(2.0)),
        ("=MAXIFS(B1:B5,C1:C5,\"=\")", Value::Number(16.0)),
        ("=SUMIFS(B1:B10,A1:A9,\"m\")", Value::Error(ErrorKind::Value)),
        ("=COUNTIFS(A1:A10,C1,B1:B9,C1)", Value::Error(ErrorKind::Value)),
        ("=SUMIF(OFFSET(A1,0,0,10,1),C1,OFFSET(B1,0,0,10,1))", Value::Number(1021.0)),
    ];
    // Empty text is not a blank cell: C3 is one and C4 the other.
    cells.push((3, 3, input("=\"\"")));
    let sum = |criterion: &str| format!("=SUMIFS(B1:B10,A1:A10,{criterion})");
    let mut cases: Vec<(String, Value)> =
        sums.iter().map(|(c, want)| (sum(c), Value::Number(*want))).collect();
    cases.extend(sums.iter().map(|(criterion, want)| {
        let count = f64::from((*want as u32).count_ones());
        (format!("=COUNTIF(A1:A10,{criterion})"), Value::Number(count))
    }));
    cases.extend(others.map(|(formula, want)| (formula.to_string(), want)));
    cells.extend(cases.iter().zip(20..).map(|((f, _), row)| (row, 5, input(f))));
    let calc = ready(&one_sheet(cells));
    let wrong: Vec<_> = cases
        .iter()
        .zip(20..)
        .map(|((formula, want), row)| (formula, want, calc.value(at(row, 5))))
        .filter(|(_, want, got)| *want != got)
        .collect();
    assert_eq!(wrong, []);
}

#[test]
fn criteria_take_every_cell_once() {
    let texts = [
        "done",
        "line1\nline2",
        "5",
        "",
        "done",
        "100%",
        ">65",
        "=foo",
        "a?b",
        "18-65",
        "zeta",
        "TRUE",
        "$5",
        "1,000",
        "45138",
    ];
    let mut cells: Vec<_> = texts
        .into_iter()
        .zip(1..)
        .map(|(text, row)| {
            let value = match text {
                "" => Input::Blank,
                "TRUE" => Input::Bool(true),
                "5" | "45138" => Input::Number(text.parse().unwrap()),
                text => Input::Text(text.into()),
            };
            (row, 1, value)
        })
        .collect();
    cells.extend((0..15).map(|n| (n + 1, 2, Input::Number(f64::from(1 << n)))));
    cells.extend([(1, 3, Input::Error(ErrorKind::Na)), (2, 3, Input::Number(-7.0))]);
    cells.extend([(3, 3, Input::Number(-1.0)), (1, 4, input("done")), (2, 4, input("<>done"))]);
    let number = Value::Number;
    let many = |one: &str, times: usize| format!("={}", vec![one; times].join("+"));
    let pairs = |pair: &str, times: usize| format!("=SUMIFS(B1:B3{})", pair.repeat(times));
    let cases: Vec<(String, Value)> = [
        ("=COUNTIF(A2,\"<>done\")", number(1.0)),
        ("=COUNTIF(A1:A15,\"<>done\")", number(13.0)),
        ("=COUNTIF(A1:A15,D2)", number(13.0)),
        (
            "=COUNTIFS(A1:A15,\"<>done\",A1:A15,\"<>zeta\",B1:B15,\"<>x\",B1:B15,\">4\")",
            number(10.0),
        ),
        // A range picked as the formula runs may be one cell.
        ("=COUNTIF(OFFSET(A1,0,0,1,1),D1)", number(1.0)),
        ("=SUMIFS(OFFSET(B1,0,0),OFFSET(A1,0,0),D1)", number(1.0)),
        ("=SUMIFS(OFFSET(B1,0,0,5,1),OFFSET(A1,0,0,5,1),D2)", number(14.0)),
        // Errors count only among the values that are met.
        ("=SUMIFS(C1:C3,A1:A3,D2)", number(-8.0)),
        ("=MAXIFS(C1:C3,A1:A3,D2)", number(-1.0)),
        ("=MINIFS(C1:C3,A1:A3,\"<>done\")", number(-7.0)),
        ("=MAXIFS(C1,A3,\"<>done\")", Value::Error(ErrorKind::Na)),
        ("=MAXIFS(C1,A3,D2)", Value::Error(ErrorKind::Na)),
        ("=COUNTIF(A1:A15,\"<>line1\nline2\")", number(14.0)),
        ("=COUNTIF(A1:A15,\"<>line1\nline3\")", number(15.0)),
        (
            "=SUMIFS(B1:B2,A1:A2,\"<>q\",B1:B2,\"<>q\",C1:C2,\"<>q\",D1:D2,\"<>q\",F1:F2,\"<>q\",\
          G1:G2,\"<>q\",H1:H2,\"<>q\")",
            number(3.0),
        ),
        // The last row has no row below it.
        ("=SUMIF(A:A,\"done\",OFFSET(B2,0,0))", number(34.0)),
        ("=SUMIF(A:A,\"done\",INDEX(B2:C9,0,1))", number(34.0)),
        ("=SUMIF(A:A,\"done\",B2)", number(34.0)),
        ("=COUNTIF(A6,A6)", number(1.0)),
        ("=COUNTIF(A1:A15,A14)", number(1.0)),
        ("=COUNTIF(A1:A15,\"<>100%\")", number(14.0)),
        ("=COUNTIF(A1:A15,\"<=\"&A7)", number(6.0)),
        ("=COUNTIF(A1:A15,\"<=\"&A8)", number(5.0)),
        ("=COUNTIF(A1:A15,\"<>#CIRC!\")", number(15.0)),
        ("=COUNTIF(A1:A15,\"<>#n/a\")", number(15.0)),
        ("=COUNTIF(A1:A15,\"<> 7/31/2023\")", number(14.0)),
        ("=COUNTIF(A1:A15,\">= 7/31/2023\")", number(1.0)),
    ]
    .map(|(formula, want)| (formula.to_string(), want))
    .into_iter()
    .chain([
        (many("COUNTIF(A1:A15,D1)", 80), number(160.0)),
        (pairs(",A1:A3,D1", 10), number(1.0)),
        (pairs(",A1:A3,\"<>done\"", 13), number(6.0)),
    ])
    .collect();
    cells.extend(cases.iter().zip(20..).map(|((f, _), row)| (row, 5, input(f))));
    // On another sheet, with more rows than this one.
    let mut book = one_sheet(cells);
    let other = (1..=40).map(|row| (row, 2, Input::Number(1.0))).collect();
    book.sheets.push(sheet("Long", other));
    let formulas = [
        ("=AVERAGEIFS(B:B,Model!A:A,\"<>done\")", number(1.0)),
        ("=COUNTIFS(Model!A:A,\"<>done\",B:B,1)", number(38.0)),
        ("=COUNTIFS(B:B,1,Model!A:A,\"<>done\")", number(38.0)),
        ("=COUNTIFS(Model!A:A,Model!D2,B:B,\"<>1\")", number(1_048_536.0)),
    ];
    let cells = formulas.iter().zip(1..).map(|((f, _), row)| (row, 3, input(f)));
    book.sheets[1].cells.extend(cells);
    let long = (1100..=1300).map(|row| (row, 5, Input::Number(2.0)));
    book.sheets[1].cells.extend(long);
    book.sheets[1].cells.push((5, 3, input("=COUNTIFS(Model!A:A,\"<>done\",E:E,2)")));
    let mut calc = ready(&book);
    let wrong: Vec<_> = cases
        .iter()
        .zip(20..)
        .map(|((formula, want), row)| (formula, want, calc.value(at(row, 5))))
        .filter(|(_, want, got)| *want != got)
        .collect();
    assert_eq!(wrong, []);
    for ((formula, want), row) in formulas.iter().zip(1..) {
        assert_eq!(calc.value(Cell::new(1, row, 3)), *want, "{formula}");
    }
    assert_eq!(calc.value(Cell::new(1, 5, 3)), number(201.0));
    // A copy knows the functions that criteria use too.
    calc.set_cells(&[Edit { cell: at(2, 4), input: input("<=done") }]).unwrap();
    let mut copy = calc.fork().unwrap();
    copy.recalculate().unwrap();
    assert_eq!(copy.value(at(22, 5)), number(9.0));
}

#[test]
fn too_many_criteria_to_split_are_unsupported() {
    let cells = vec![
        (1, 1, Input::Number(1.0)),
        (1, 2, input("x")),
        (1, 3, Input::Formula(format!("IFERROR(COUNTIFS({}),0)", ["A1,B1"; 11].join(",")))),
    ];
    let mut cells = cells;
    let labels = ["A1,\"type: a\""; 11].join(",");
    cells.push((1, 4, Input::Formula(format!("COUNTIFS({labels})"))));
    let calc = ready(&one_sheet(cells));
    assert_eq!(calc.value(at(1, 3)), Value::Error(ErrorKind::Unsupported));
    assert_eq!(calc.value(at(1, 4)), Value::Number(0.0));
}

#[test]
fn times_in_criteria_are_numbers() {
    let hours = |h: f64| Input::Number(h / 24.0);
    let day = 45138.0;
    let column = [
        hours(5.0),
        hours(5.5),
        hours(6.0),
        hours(17.5),
        Input::Number(day + 5.5 / 24.0),
        Input::Number(day + 0.25),
        hours(25.5),
        Input::Number(1.0),
        Input::Number(1.0 / 86400.0),
        input("5:30"),
        input("team"),
        Input::Number(330.5 / 86400.0),
        hours(14.5),
    ];
    let mut cells: Vec<_> = column.into_iter().zip(1..).map(|(v, row)| (row, 1, v)).collect();
    cells.extend([(1, 2, input(">5:30")), (2, 2, hours(5.5))]);
    let cases = [
        ("\">5:30\"", 7.0),
        ("\">=5:30\"", 8.0),
        ("\"<5:30\"", 3.0),
        ("\"<=5:30\"", 4.0),
        ("\"5:30\"", 2.0),
        ("\"<>5:30\"", 11.0),
        ("B1", 7.0),
        ("B2", 1.0),
        ("\">=5:30 pm\"", 5.0),
        ("\"=2:30 PM\"", 1.0),
        ("\"5 AM\"", 1.0),
        ("\">7/31/2023 5:30\"", 1.0),
        ("\">=7/31/2023 5:30\"", 2.0),
        ("\"=25:30\"", 1.0),
        ("\"=24:00\"", 1.0),
        ("\"<=0:00:01\"", 1.0),
        ("\"=5:30.5\"", 1.0),
        ("\"=0:330\"", 1.0),
        ("\"team\"", 1.0),
        // Not times.
        ("\"<>0.5:30\"", 13.0),
        ("\"<>5:30%\"", 13.0),
        ("\"<>1e0:30\"", 13.0),
        ("\"<>0:1,800\"", 13.0),
        ("\"<>+5:30\"", 13.0),
        ("\"<>team\"", 12.0),
    ];
    let formula = |(criterion, _): &(&str, f64)| input(&format!("=COUNTIF(A1:A13,{criterion})"));
    cells.extend(cases.iter().zip(1..).map(|(case, row)| (row, 3, formula(case))));
    let calc = ready(&one_sheet(cells));
    for ((criterion, want), row) in cases.iter().zip(1..) {
        assert_eq!(calc.value(at(row, 3)), Value::Number(*want), "{criterion}");
    }
}

#[test]
fn dates_in_criteria_are_read_as_excel_does() {
    let year = {
        let Value::Number(year) = alone("=YEAR(TODAY())") else { panic!("no year") };
        year
    };
    let this_year = |month: u32, day: u32| {
        let Value::Number(date) = alone(&format!("=DATE({year},{month},{day})")) else {
            panic!("no date")
        };
        date
    };
    let day = 45138.0; // 31 July 2023
    let dates = [
        ("31 Jul 2023", day),
        ("31-JUL-23", day),
        ("31/jul/2023", day),
        ("July 31, 2023", day),
        (" 31 July 2023 ", day),
        ("7/31/2023", day),
        ("7-31-23", day),
        ("2023 - 07 - 31", day),
        ("Jul 2023", day - 30.0),
        ("2023-07", day - 30.0),
        ("7/2023", day - 30.0),
        ("Dec-99", 36495.0),
        ("1-0", 36526.0),
        ("29-Feb-1900", 60.0),
        ("1/1/1900", 1.0),
        ("5-9", this_year(5, 9)),
        ("5 - 9", this_year(5, 9)),
        ("Jul-23", this_year(7, 23)),
        ("31 jul", this_year(7, 31)),
        ("31 Jul 2023 6:00", day + 0.25),
        ("July 31, 2023 6:00 PM", day + 0.75),
        ("7/31/2023 6 PM", day + 0.75),
        ("31-Jul-2023 24:00", day + 1.0),
    ];
    let texts = [
        "13/5/2023",
        "30 Feb 2023",
        "18-24",
        "0-5",
        "2023-24",
        "123-45-6789",
        "31st July 2023",
        "May",
        "March 2023 sales",
        "Q3 2023",
        "2023-07-31T05:30",
        "1/1/1850",
        "10.1.0.20",
        "MAR 1234",
        "Mar 12345",
    ];
    let unsure = [
        "Jul 31 2023",
        "31Jul2023",
        "Jul-31-2023",
        "Sept 5, 2023",
        "Monday, July 31, 2023",
        "2023 Jul",
        "31-Apr",
        "15-7",
        "1 1/2",
        "7/31-2023",
        "25-10-20",
        "5:30 7/31/2023",
    ];
    // Each has a column: its number if it has one, two other numbers, the same text, and other texts.
    let dates = dates.iter().map(|(text, number)| (*text, Some(*number), true));
    let texts = texts.iter().map(|text| (*text, None, true));
    let cases: Vec<_> =
        dates.chain(texts).chain(unsure.iter().map(|text| (*text, None, false))).collect();
    let mut cells = Vec::new();
    let mut wanted = Vec::new();
    for (col, (text, number, sure)) in (1..).zip(&cases) {
        let column =
            [Input::Number(number.unwrap_or(777.0)), Input::Number(0.0), Input::Number(200_000.0)];
        let others = [input(text), input("zz"), input(&format!("{text}5"))];
        cells.extend(column.into_iter().chain(others).zip(1..).map(|(v, row)| (row, col, v)));
        let dated = number.is_some();
        // How many cells are the same, are not, and are after it.
        let counts = [
            ("", if dated { 2 } else { 1 }),
            ("<>", if dated { 4 } else { 5 }),
            (">", if dated { 1 } else { u32::MAX }),
        ];
        for (place, (sign, count)) in (0..).zip(counts) {
            if count == u32::MAX && *sure {
                continue;
            }
            let held = 10 + place;
            cells.push((held, col, Input::Text(format!("{sign}{text}"))));
            let range = format!("INDEX($A$1:$CZ$6,0,{col})");
            let own = format!("INDEX($A${held}:$CZ${held},1,{col})");
            let formulas = [
                format!("=COUNTIF({range},\"{sign}{text}\")"),
                format!("=COUNTIF({range},{own})"),
                format!("=IFERROR(COUNTIF({range},{own}),-1)"),
            ];
            for (row, formula) in (20 + place * 3..).zip(formulas) {
                cells.push((row, col, Input::formula(&formula)));
                let want = if *sure {
                    Value::Number(f64::from(count))
                } else {
                    Value::Error(ErrorKind::Unsupported)
                };
                wanted.push((at(row, col), formula, format!("{sign}{text}"), want));
            }
        }
    }
    let calc = ready(&one_sheet(cells));
    for (cell, formula, criterion, want) in wanted {
        assert_eq!(calc.value(cell), want, "{criterion}: {formula}");
    }
}

#[test]
fn text_that_only_looks_like_a_date_to_ironcalc() {
    let cells = [input("1.2.10"), Input::Number(40180.0), input("1.2.100"), input("b")];
    let mut cells: Vec<_> = cells.into_iter().zip(1..).map(|(v, row)| (row, 1, v)).collect();
    cells.push((1, 2, input("=COUNTIF(A1:A4,\"1.2.10\")")));
    cells.push((2, 2, input("=COUNTIF(A1:A4,\">1.2.10\")")));
    let mut calc = Calc::load(&one_sheet(cells)).unwrap();
    let failed = calc.recalculate().unwrap().failed;
    assert_eq!(calc.value(at(1, 2)), Value::Number(1.0));
    assert_eq!(calc.value(at(2, 2)), Value::Error(ErrorKind::Unsupported));
    assert!(failed[0].why.contains("looks like a date"), "{failed:?}");
}

#[test]
fn two_tildes_in_a_criterion_are_one() {
    let texts = ["a~b", "a~~b", "ab", "a*", "a~bc"];
    let mut cells: Vec<_> =
        texts.iter().zip(1..).map(|(text, row)| (row, 1, input(text))).collect();
    let cases = [("=a~~b", 1.0), ("a~~b", 1.0), ("<>a~~b", 4.0), ("a~~b*", 2.0), ("a~*", 1.0)];
    for ((criterion, _), row) in cases.iter().zip(1..) {
        cells.push((row, 2, Input::Text((*criterion).into())));
        cells.push((row, 3, Input::formula(format!("=COUNTIF(A1:A5,B{row})"))));
        cells.push((row, 4, Input::formula(format!("=COUNTIF(A1:A5,\"{criterion}\")"))));
    }
    let calc = ready(&one_sheet(cells));
    for ((criterion, want), row) in cases.iter().zip(1..) {
        assert_eq!(calc.value(at(row, 3)), Value::Number(*want), "{criterion} in a cell");
        assert_eq!(calc.value(at(row, 4)), Value::Number(*want), "{criterion}");
    }
}

#[test]
fn a_date_that_is_not_read_is_never_hidden() {
    let column = [45138.0, 45108.0, 0.0, 200_000.0].map(Input::Number);
    let mut cells: Vec<_> = column.into_iter().zip(1..).map(|(v, row)| (row, 1, v)).collect();
    let texts = ["Jul 31 2023", "x", "Jul 2023 ", "Jul 31 2023 ", "<>7-31-2023"];
    cells.extend(texts.iter().zip(1..).map(|(text, row)| (row, 2, input(text))));
    let others = ["7-31-2023", "7/31/2023", "y"];
    cells.extend(others.iter().zip(5..).map(|(text, row)| (row, 1, input(text))));
    let unsupported = Value::Error(ErrorKind::Unsupported);
    let cases = [
        ("=IFERROR(SUM(COUNTIF(A1:A7,B1:B2)),0)", unsupported.clone()),
        ("=IFERROR(SUM(COUNTIF(A1:A7,{\"Jul 31 2023\",\"x\"})),0)", unsupported.clone()),
        ("=IFERROR(SUM(COUNTIF(A1:A7,{\"Jul 2023\",\"x\"})),0)", Value::Number(1.0)),
        ("=COUNTIF(A1:A7,\">\"&COUNTIF(A1:A7,B1))", unsupported.clone()),
        ("=SUMIF(A1:A7,\">\"&COUNTIF(A1:A7,\"Jul 31 2023\"),A1:A7)", unsupported.clone()),
        ("=COUNTIF(A1:A7,B3)", Value::Number(1.0)),
        ("=COUNTIF(A1:A7,B4)", unsupported.clone()),
        // Not in the function that would hide it.
        ("=IF(ISNUMBER(A1),7,COUNTIF(A1:A7,B1))", Value::Number(7.0)),
        ("=IFERROR(IF(D1=\"\",7,COUNTIF(A1:A7,B1)),0)", Value::Number(7.0)),
        ("=IFERROR(IF(D1=\"\",IF(A3,7,COUNTIF(A1:A7,B1)),7),0)", unsupported.clone()),
        ("=IF(D1=\"\",7,IFERROR(COUNTIF(A1:A7,B1),0))", Value::Number(7.0)),
        ("=IFERROR(IF(1/A3,COUNTIF(A1:A7,B1),7),8)", Value::Number(8.0)),
        // The number and the same text are left out.
        ("=COUNTIF(A1:A7,B5)", Value::Number(5.0)),
    ];
    for ((formula, _), row) in cases.iter().zip(1..) {
        cells.push((row, 3, Input::formula(*formula)));
    }
    let calc = ready(&one_sheet(cells));
    for ((formula, want), row) in cases.iter().zip(1..) {
        assert_eq!(calc.value(at(row, 3)), *want, "{formula}");
    }
}

/// Formulas Excel has computed: lookups over blank cells, functions of one value given two, subtotals of
/// rows that do not all show, and criteria.
#[test]
fn excel_agrees() {
    let known: serde_json::Value = serde_json::from_str(include_str!("excel.json")).unwrap();
    const TITLES: [&str; 6] = ["Blanks", "Arrays", "Hidden", "Filtered", "Criteria", "Lookups"];
    let sheets = TITLES.map(|title| {
        let cells = |key: &str| known[title][key].as_array().unwrap().iter();
        let number = |v: &serde_json::Value| v.as_u64().unwrap() as u32;
        let data = cells("data").map(|d| {
            let value = match &d[2] {
                serde_json::Value::String(text) => input(text),
                serde_json::Value::Bool(logical) => Input::Bool(*logical),
                value => Input::Number(value.as_f64().unwrap()),
            };
            (number(&d[0]), number(&d[1]), value)
        });
        let formulas =
            cells("formulas").map(|f| (number(&f[0]), 2, Input::formula(f[1].as_str().unwrap())));
        let rows =
            |key: &str| known[title][key].as_array().map(|rows| rows.iter().map(number).collect());
        Sheet {
            hidden_rows: rows("hidden_rows").unwrap_or_default(),
            filtered_rows: rows("filtered_rows").unwrap_or_default(),
            ..sheet(title, data.chain(formulas).collect())
        }
    });
    let calc = ready(&Workbook { sheets: sheets.to_vec(), ..Workbook::default() });
    let mut wrong = Vec::new();
    let mut unsupported = Vec::new();
    for (at, title) in TITLES.iter().enumerate() {
        for f in known[*title]["formulas"].as_array().unwrap() {
            let formula = f[1].as_str().unwrap();
            let same =
                match (calc.value(Cell::new(at as u32, f[0].as_u64().unwrap() as u32, 2)), &f[2]) {
                    (Value::Error(ErrorKind::Unsupported), _) => {
                        unsupported.push(formula);
                        continue;
                    }
                    (Value::Error(error), want) => want.as_str() == Some(error.code()),
                    (Value::Number(n), want) => want
                        .as_f64()
                        .is_some_and(|want| (n - want).abs() <= 1e-9 * want.abs().max(1.0)),
                    _ => false,
                };
            if !same {
                wrong.push(formula);
            }
        }
    }
    assert_eq!(wrong, [""; 0]);
    // In an array formula Excel took the first value alone in these. A plain one is not checked yet.
    assert_eq!(unsupported.len(), 3, "{unsupported:?}");
}

#[test]
fn json_keeps_every_bit_of_a_number() {
    let mut session = wire::Session::default();
    assert!(session.answer(r#"{"op":"read"}"#).contains("error"));
    assert!(session.answer(r#"{"op":"recalculate"}"#).contains("Load a workbook first"));
    let tricky = 0.1 + 0.2;
    let load = serde_json::json!({ "op": "load", "workbook": { "sheets": [{
        "name": "S",
        "cells": [[1, 1, tricky], [1, 2, { "formula": "=A1" }], [1, 3, { "error": "#N/A" }], [1, 4, "t"]],
    }] } });
    session.answer(&load.to_string());
    let range = r#"{"op":"read","range":{"sheet":0,"top":1,"left":1,"bottom":1048576,"right":9}}"#;
    assert_eq!(
        session.answer(range),
        format!(r##"{{"ok":[[1,1,{tricky}],[1,2,{tricky}],[1,3,{{"error":"#N/A"}}],[1,4,"t"]]}}"##)
    );
    let failed = session.answer(r#"{"op":"load","workbook":{"sheets":[]}}"#);
    assert!(failed.contains("error"));
    assert!(
        session.answer(range).contains("ok"),
        "a failed load keeps the workbook that was there"
    );
}

#[test]
fn the_functions_ironcalc_lacks_are_known() {
    // When an upgrade adds one of these, take it off the list: a change here is worth reading.
    let lacking: Vec<&str> = functions::all().filter(|name| !supported(name)).collect();
    println!("{}", lacking.join(" "));
    for finance in ["XLOOKUP", "XIRR", "XNPV", "IRR", "SUMIFS", "EOMONTH", "LET", "FILTER", "PMT"] {
        assert!(!lacking.contains(&finance), "{finance}");
    }
}

fn supported(function: &str) -> bool {
    let calc =
        Calc::load(&one_sheet(vec![(1, 1, Input::Formula(format!("={function}(1)")))])).unwrap();
    calc.failed().is_empty()
}
