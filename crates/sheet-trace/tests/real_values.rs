//! A made-up tea subscription, calculated by the real engine: a sound model gives no false alarms, the
//! mistakes put into it are found, and both sides agree on what each formula reads.

use std::collections::{BTreeMap, BTreeSet};

use sheet_calc::Engine;
use sheet_kit::SheetKit;
use sheet_model::address::col_name;
use sheet_model::book::{Book, Files};
use sheet_model::calc::{CalcEngine, CellRef, RangeRef};
use sheet_model::reference::SheetRange;
use sheet_model::{CellRange, CellValue};
use sheet_trace::{Graph, Model, Scope, audit, explain};

const INPUTS: &str = r##"# sheet: Inputs
A1   "Harbor Tea Club"
A4   "Assumption"  @header
B4   "Value"  @header
C4   "Source"  @header
A5   "First month"
B5   2026-01-01  @input fmt:month
C5   "Launch plan"
A6   "Members at the start"
B6   1200  @input fmt:integer
C6   "Waiting list"
A7   "Members who leave each month"
B7   0.045  @input fmt:percent1
C7   "Trial year"
A8   "Price per box"
B8   24  @input fmt:currency2
C8   "Price list"
A9   "Cost per box"
B9   13.5  @input fmt:currency2
C9   "Supplier quote"
A10   "Fixed costs per month"
B10   14500  @input fmt:currency0
C10   "Budget"
A11   "Signup growth per month"
B11   0.03  @input fmt:percent1
C11   "Assumed"
A13   "Source: channel report"
A14   "Channel"  @header
B14   "Monthly budget"  @header
C14   "Cost per signup"  @header
D14   "Signups"  @header
E14   "Share of signups"  @header
A15   "Search"
B15   2400  @input fmt:currency0
C15   20  @input fmt:currency2
D15   =Channels[[#This Row],[Monthly budget]]/Channels[[#This Row],[Cost per signup]]  fill:D15:D18 fmt:integer
E15   =Channels[[#This Row],[Signups]]/SUM(Channels[Signups])  fill:E15:E18 fmt:percent0
A16   "Friends of members"
B16   900  @input fmt:currency0
C16   9  @input fmt:currency2
A17   "Market stalls"
B17   750  @input fmt:currency0
C17   15  @input fmt:currency2
A18   "Podcasts"
B18   1100  @input fmt:currency0
C18   27.5  @input fmt:currency2
A19   "All channels"  @total
B19   =SUBTOTAL(109,Channels[Monthly budget])  @total fmt:currency0
C19   =Channels[[#Totals],[Monthly budget]]/Channels[[#Totals],[Signups]]  @total fmt:currency2
D19   =SUBTOTAL(109,Channels[Signups])  @total fmt:integer
E19   =SUBTOTAL(109,Channels[Share of signups])  @total fmt:percent0
"##;

const SUMMARY: &str = r##"# sheet: Summary
A1   "The first year"
A3   "Revenue"
B3   =SUM(Months!B9:M9)  fmt:currency0
A4   "Profit"
B4   =SUM(Months!B13:M13)  fmt:currency0
A5   "Profit as a share of revenue"
B5   =YearProfit/B3  fmt:percent1
A6   "Members at the end"
B6   =INDEX(Months!B7:M7,12)  fmt:integer
A7   "First profitable month"
B7   =IFERROR(TEXT(INDEX(Months!B3:M3,MATCH(TRUE,INDEX(Months!B13:M13>0,0),0)),"mmm yyyy"),"Not this year")
A8   "Cheapest channel"
B8   =INDEX(Channels[Channel],MATCH(MIN(Channels[Cost per signup]),Channels[Cost per signup],0))
A9   "Boxes sold"
B9   =SUM(Months!B7:M7)  fmt:integer
A11   "Profit adds up"
B11   =ROUND(YearProfit-Months!M14,2)=0  @check
A12   "Members add up"
B12   =ROUND(StartingMembers+SUM(Months!B5:M6)-B6,6)=0  @check
"##;

/// The sheets as cells and their lines, so a test can change one.
fn sheets() -> BTreeMap<&'static str, BTreeMap<String, String>> {
    let mut months = BTreeMap::new();
    let rows = [
        (3, "Month", "=FirstMonth", "=EDATE({prev}3,1)", "@header fmt:month"),
        (4, "Members at the start", "=StartingMembers", "={prev}7", "fmt:integer"),
        (
            5,
            "New members",
            "=Channels[[#Totals],[Signups]]",
            "={prev}5*(1+SignupGrowth)",
            "fmt:integer",
        ),
        (6, "Members who leave", "=-{col}4*MonthlyChurn", "=-{col}4*MonthlyChurn", "fmt:integer"),
        (
            7,
            "Members at the end",
            "=SUM({col}4:{col}6)",
            "=SUM({col}4:{col}6)",
            "@total fmt:integer",
        ),
        (9, "Revenue", "={col}7*PricePerBox", "={col}7*PricePerBox", "fmt:currency0"),
        (10, "Boxes", "=-{col}7*CostPerBox", "=-{col}7*CostPerBox", "fmt:currency0"),
        (11, "Channels", "=-Channels[[#Totals],[Monthly budget]]", "={prev}11", "fmt:currency0"),
        (12, "Fixed costs", "=-FixedCosts", "=-FixedCosts", "fmt:currency0"),
        (13, "Profit", "=SUM({col}9:{col}12)", "=SUM({col}9:{col}12)", "@total fmt:currency0"),
        (14, "Profit so far", "={col}13", "={prev}14+{col}13", "fmt:currency0"),
    ];
    for (row, label, first, next, attributes) in rows {
        months.insert(format!("A{row}"), format!("\"{label}\""));
        for col in 2..=13 {
            let formula = if col == 2 { first } else { next };
            let formula =
                formula.replace("{col}", &col_name(col)).replace("{prev}", &col_name(col - 1));
            months.insert(format!("{}{row}", col_name(col)), format!("{formula}  {attributes}"));
        }
    }
    let lines = |text: &str| {
        let cells = text.lines().filter(|line| !line.starts_with('#'));
        let cells = cells.filter_map(|line| line.split_once("   "));
        cells.map(|(at, line)| (at.to_string(), line.to_string())).collect()
    };
    BTreeMap::from([("Inputs", lines(INPUTS)), ("Months", months), ("Summary", lines(SUMMARY))])
}

/// Reads the workbook with some cells changed.
fn book(changes: &[(&str, &str)]) -> Book {
    let mut sheets = sheets();
    for (at, line) in changes {
        let (sheet, cell) = at.split_once('!').unwrap();
        sheets.get_mut(sheet).unwrap().insert(cell.into(), line.to_string());
    }
    let mut files = Files::new();
    for (name, cells) in sheets {
        let at = |cell: &str| cell.parse::<sheet_model::CellPos>().unwrap();
        let cells: BTreeMap<_, _> = cells.iter().map(|(cell, line)| (at(cell), line)).collect();
        let lines = cells.into_iter().map(|(cell, line)| format!("{cell}   {line}\n"));
        let text = format!("# sheet: {name}\n{}", lines.collect::<String>());
        files.insert(format!("sheets/{}.cells", name.to_lowercase()), text);
    }
    let names = [
        ("FirstMonth", "Inputs!$B$5"),
        ("StartingMembers", "Inputs!$B$6"),
        ("MonthlyChurn", "Inputs!$B$7"),
        ("PricePerBox", "Inputs!$B$8"),
        ("CostPerBox", "Inputs!$B$9"),
        ("FixedCosts", "Inputs!$B$10"),
        ("SignupGrowth", "Inputs!$B$11"),
        ("YearProfit", "Summary!$B$4"),
    ];
    let names = names.map(|(name, at)| serde_json::json!({ "name": name, "ref": at }));
    let workbook = serde_json::json!({
        "version": 1,
        "name": "Harbor Tea Club",
        "sheets": [{ "id": "summary" }, { "id": "inputs" }, { "id": "months" }],
        "names": names,
    });
    files.insert("workbook.json".into(), workbook.to_string());
    let table = serde_json::json!({
        "version": 1,
        "name": "Channels",
        "ref": "Inputs!A14:E19",
        "columns": ["Channel", "Monthly budget", "Cost per signup", "Signups", "Share of signups"],
        "totals": true,
    });
    files.insert("tables/channels.json".into(), table.to_string());
    let (book, problems) = Book::read(&files).unwrap();
    assert!(problems.is_empty(), "{problems:?}");
    book
}

fn calculated(book: &Book) -> Engine {
    let mut engine = Engine::new();
    engine.load(&book.calc()).unwrap();
    engine.recalculate().unwrap();
    engine
}

/// The findings, as `rule address`.
fn findings(changes: &[(&str, &str)]) -> Vec<String> {
    let book = book(changes);
    let engine = calculated(&book);
    let kit = SheetKit::neutral();
    let model = Model::new(&book, &kit, |at| engine.value(at).unwrap());
    let findings = audit(&model, Scope::default());
    findings.into_iter().map(|f| format!("{} {}", f.rule, f.address)).collect()
}

#[test]
fn a_sound_model_gives_no_false_alarms() {
    assert_eq!(findings(&[]), Vec::<String>::new());
}

#[test]
fn mistakes_put_into_it_are_found() {
    for (cell, line, expected) in [
        ("Months!F9", "31000  fmt:currency0", "broken-pattern Months!F9"),
        ("Months!G10", "=-F7*CostPerBox  fmt:currency0", "broken-pattern Months!G10"),
        ("Months!H12", "=-FixedCosts*1.1  fmt:currency0", "hard-coded-number Months!H12"),
        ("Months!M14", "=L14+L13  fmt:currency0", "failed-check Summary!B11"),
        ("Inputs!B8", "\"24\"  @input fmt:currency2", "text-reference Months!B9:M9"),
        ("Inputs!C19", "=B19/F19  @total", "empty-reference Inputs!C19"),
        ("Inputs!C19", "=B19/F19  @total", "formula-error Inputs!C19"),
        ("Inputs!B6", "=Months!M7  fmt:integer", "circular-reference Inputs!B6"),
        ("Months!C4", "=Inputs!$B$6  fmt:integer", "unnamed-input Inputs!B6"),
        ("Inputs!B12", "7  @input", "unused-input Inputs!B12"),
        ("Inputs!B9", "13.5  fmt:currency2", "input-not-styled Inputs!B9"),
        ("Summary!B9", "=B3+B5  fmt:currency0", "mixed-units Summary!B9"),
    ] {
        let found = findings(&[(cell, line)]);
        assert!(found.iter().any(|f| f == expected), "{cell} {line}: {found:?}");
    }
}

#[test]
fn both_agree_on_what_each_formula_reads() {
    let book = book(&[]);
    let engine = calculated(&book);
    let graph = Graph::build(&book.calc());
    let cells = |ranges: Vec<RangeRef>| -> BTreeSet<CellRef> {
        let each = |r: RangeRef| r.range.cells().map(move |cell| CellRef { sheet: r.sheet, cell });
        ranges.into_iter().flat_map(each).collect()
    };
    let mut count = 0;
    for (at, formula) in graph.formulas() {
        let ours = cells(formula.reads.iter().map(|read| read.range).collect());
        let theirs = cells(engine.precedents(at).unwrap());
        assert_eq!(ours, theirs, "{} {}", graph.cell_address(at), formula.text);
        let readers = graph.readers(RangeRef { sheet: at.sheet, range: CellRange::cell(at.cell) });
        assert_eq!(readers, engine.dependents(at).unwrap(), "{}", graph.cell_address(at));
        count += 1;
    }
    assert!(count > 140);
}

#[test]
fn explain_goes_back_to_the_inputs() {
    let book = book(&[]);
    let engine = calculated(&book);
    let kit = SheetKit::neutral();
    let model = Model::new(&book, &kit, |at| engine.value(at).unwrap());
    let range: SheetRange = "Summary!B5".parse().unwrap();
    let explained = explain(&model, CellRef { sheet: 0, cell: range.range.start });
    assert!(matches!(
        engine.value(CellRef { sheet: 0, cell: range.range.start }),
        Ok(CellValue::Number(_))
    ));
    let inputs: Vec<_> = explained.inputs.iter().map(|i| i.cited.address.as_str()).collect();
    for input in ["Inputs!B6", "Inputs!B7", "Inputs!B8", "Inputs!B9", "Inputs!B10", "Inputs!B11"] {
        assert!(inputs.contains(&input), "{input} is missing from {inputs:?}");
    }
}
