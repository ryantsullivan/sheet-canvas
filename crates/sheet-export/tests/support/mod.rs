//! Two made-up workbooks, calculated with IronCalc, that the tests and the example write out.
//!
//! `model` is the workbook a person opens in Excel to check an export by eye. `edges` holds the
//! values and names that are easy to get wrong in the file format.

use ironcalc_base::Model;
use ironcalc_base::expressions::token::Error;
use ironcalc_base::types::{self as ic, ArrayKind, FormulaValue, SpillValue};
use sheet_export::{
    Align, ArrayFormula, Axis, Band, Book, Border, Cell, Chart, ChartKind, ChartLook, ChartRange,
    Comment, Conditional, ConditionalRule, Legend, Line, Name, ScaleAt, Series, SeriesName, Sheet,
    Style, Table, Theme, Validation, ValidationRule, Vertical,
};
use sheet_model::files::{Comparison, IconSet, Op, Operand};
use sheet_model::{CellPos, CellRange, CellValue, ErrorCode};

pub fn pos(a1: &str) -> CellPos {
    a1.parse().unwrap()
}

const INK: u32 = 0x1F2933;
const QUIET: u32 = 0x5F6B76;
const INPUT: u32 = 0x1F4FBF;
const INPUT_FILL: u32 = 0xEEF3FD;
const RULE: u32 = 0xB8C0C8;
const TEAL: u32 = 0x0F766E;
const SAND: u32 = 0xD9A95B;

fn text() -> Style {
    Style { font: Some("Calibri".into()), size: Some(11.0), color: Some(INK), ..Style::default() }
}

fn number(format: &str) -> Style {
    Style { number_format: Some(format.into()), ..text() }
}

fn input(format: &str) -> Style {
    Style { color: Some(INPUT), fill: Some(INPUT_FILL), ..number(format) }
}

fn title() -> Style {
    Style { size: Some(16.0), bold: true, ..text() }
}

fn quiet() -> Style {
    Style { color: Some(QUIET), italic: true, ..text() }
}

fn header(align: Align) -> Style {
    Style {
        bold: true,
        align: Some(align),
        border: Border { bottom: Some((Line::Thin, RULE)), ..Border::default() },
        ..text()
    }
}

fn total(format: &str) -> Style {
    Style {
        bold: true,
        border: Border { top: Some((Line::Thin, RULE)), ..Border::default() },
        ..number(format)
    }
}

/// A sheet written the way a person types: `=` starts a formula, a number is a number.
trait Fill {
    fn put(&mut self, at: &str, typed: &str, style: Style) -> &mut Self;
    fn note(&mut self, at: &str, text: &str) -> &mut Self;
}

impl Fill for Sheet {
    fn put(&mut self, at: &str, typed: &str, style: Style) -> &mut Self {
        let (value, formula) = match typed.parse() {
            Ok(n) => (CellValue::Number(n), None),
            Err(_) if typed.starts_with('=') => (CellValue::Blank, Some(typed.into())),
            Err(_) if typed.is_empty() => (CellValue::Blank, None),
            Err(_) => (CellValue::Text(typed.into()), None),
        };
        self.cells.insert(pos(at), Cell { value, formula, style, ..Cell::default() });
        self
    }

    fn note(&mut self, at: &str, text: &str) -> &mut Self {
        self.cells.get_mut(&pos(at)).unwrap().comments =
            vec![Comment { author: "Sam".into(), text: text.into(), at: None }];
        self
    }
}

/// A made-up brand's colours in Excel's menus and in its charts.
fn brand(book: &mut Book) {
    book.theme = Some(Theme {
        name: "Harbor".into(),
        colors: [
            INK, 0xFFFFFF, QUIET, 0xF4F1EA, TEAL, SAND, INPUT, 0x8A5A83, 0x5B8C5A, 0xB4552D, INPUT,
            QUIET,
        ],
    });
    book.chart_look = ChartLook {
        font: Some("Calibri".into()),
        size: 9.0,
        text: Some(QUIET),
        title_size: 12.0,
        title_color: Some(INK),
        axis: Some(RULE),
        gap: 60,
        ..ChartLook::default()
    };
}

fn widths(sizes: &[(u32, u32)]) -> Vec<Band> {
    let band = |&(col, size): &(u32, u32)| Band {
        first: col,
        last: col,
        size: Some(size.into()),
        ..Band::default()
    };
    sizes.iter().map(band).collect()
}

fn range(sheet: &str, a1: &str) -> ChartRange {
    ChartRange { sheet: sheet.into(), range: a1.parse().unwrap() }
}

fn series(name: SeriesName, sheet: &str, categories: &str, values: &str, color: u32) -> Series {
    Series {
        texts: None,
        is_listed: true,
        points: Vec::new(),
        name,
        categories: Some(range(sheet, categories)),
        values: range(sheet, values),
        color: Some(color),
        below: None,
        labels: false,
        label_format: None,
        second_axis: false,
    }
}

fn dollars(title: &str) -> Axis {
    Axis { title: Some(title.into()), format: Some("$#,##0".into()), ..Axis::default() }
}

/// A year of a made-up tea subscription: inputs with names, a table of channels, twelve months of
/// formulas, and a summary with two charts.
pub fn model() -> Book {
    let mut book =
        Book { title: Some("Harbor Tea Club: first-year model".into()), ..Book::default() };

    let mut inputs = Sheet { name: "Inputs".into(), hide_gridlines: true, ..Sheet::default() };
    inputs.columns = widths(&[(1, 215), (2, 103), (3, 124), (4, 89), (5, 117)]);
    inputs.put("A1", "Harbor Tea Club", title());
    inputs.put(
        "A2",
        "Made-up figures. Blue cells are inputs; change them and the rest follows.",
        quiet(),
    );
    inputs.put("A4", "Assumption", header(Align::Left)).put("B4", "Value", header(Align::Right));
    for (row, label, name, value, format) in [
        (5, "First month", "FirstMonth", "46023", "mmm yyyy"),
        (6, "Members at the start", "StartingMembers", "1200", "#,##0"),
        (7, "Members who leave each month", "MonthlyChurn", "0.045", "0.0%"),
        (8, "Price per box", "PricePerBox", "24", "$#,##0.00"),
        (9, "Cost per box", "CostPerBox", "13.5", "$#,##0.00"),
        (10, "Fixed costs per month", "FixedCosts", "14500", "$#,##0"),
        (11, "Signup growth per month", "SignupGrowth", "0.03", "0.0%"),
    ] {
        inputs.put(&format!("A{row}"), label, text()).put(&format!("B{row}"), value, input(format));
        let refers_to = format!("=Inputs!$B${row}");
        book.names.push(Name { name: name.into(), refers_to, sheet: None });
    }
    inputs.note("B7", "An assumption for the example. A real model names its source here.");
    let headers = ["Channel", "Monthly budget", "Cost per signup", "Signups", "Share of signups"];
    for (col, name) in ["A", "B", "C", "D", "E"].into_iter().zip(headers) {
        let align = if col == "A" { Align::Left } else { Align::Right };
        inputs.put(&format!("{col}14"), name, header(align));
    }
    for (row, channel, budget, cost) in [
        (15, "Search", "2400", "20"),
        (16, "Friends of members", "900", "9"),
        (17, "Market stalls", "750", "15"),
        (18, "Podcasts", "1100", "27.5"),
    ] {
        inputs.put(&format!("A{row}"), channel, text());
        inputs.put(&format!("B{row}"), budget, input("$#,##0"));
        inputs.put(&format!("C{row}"), cost, input("$#,##0.00"));
        inputs.put(
            &format!("D{row}"),
            "=[@[Monthly budget]]/[@[Cost per signup]]",
            number("#,##0"),
        );
        inputs.put(&format!("E{row}"), "=[@Signups]/SUM(Channels[Signups])", number("0%"));
    }
    inputs.put("A19", "All channels", total("General"));
    inputs.put("B19", "=SUBTOTAL(109,Channels[Monthly budget])", total("$#,##0"));
    inputs.put(
        "C19",
        "=Channels[[#Totals],[Monthly budget]]/Channels[[#Totals],[Signups]]",
        total("$#,##0.00"),
    );
    inputs.put("D19", "=SUBTOTAL(109,Channels[Signups])", total("#,##0"));
    inputs.put("E19", "=SUBTOTAL(109,Channels[Share of signups])", total("0%"));
    inputs.tables.push(Table {
        name: "Channels".into(),
        range: "A14:E19".parse().unwrap(),
        columns: headers.map(Into::into).into(),
        totals: true,
        banded: false,
        filters: Vec::new(),
    });

    let mut months = Sheet { name: "Months".into(), freeze: Some(pos("B4")), ..Sheet::default() };
    months.hide_gridlines = true;
    months.columns = widths(&[(1, 187)]);
    months.put("A1", "Month by month", title()).put("A3", "", header(Align::Left));
    let rows = [
        (4, "Members at the start", "=StartingMembers", "={prev}7", "#,##0"),
        (5, "New members", "=Channels[[#Totals],[Signups]]", "={prev}5*(1+SignupGrowth)", "#,##0"),
        (6, "Members who leave", "=-{col}4*MonthlyChurn", "=-{col}4*MonthlyChurn", "#,##0;-#,##0"),
        (7, "Members at the end", "=SUM({col}4:{col}6)", "=SUM({col}4:{col}6)", "#,##0"),
        (9, "Revenue", "={col}7*PricePerBox", "={col}7*PricePerBox", "$#,##0"),
        (10, "Boxes", "=-{col}7*CostPerBox", "=-{col}7*CostPerBox", "$#,##0;-$#,##0"),
        (11, "Channels", "=-Channels[[#Totals],[Monthly budget]]", "={prev}11", "$#,##0;-$#,##0"),
        (12, "Fixed costs", "=-FixedCosts", "=-FixedCosts", "$#,##0;-$#,##0"),
        (13, "Profit", "=SUM({col}9:{col}12)", "=SUM({col}9:{col}12)", "$#,##0;-$#,##0"),
        (14, "Profit so far", "={col}13", "={prev}14+{col}13", "$#,##0;-$#,##0"),
    ];
    let letters: Vec<String> = (2..=13).map(sheet_model::address::col_name).collect();
    for (i, col) in letters.iter().enumerate() {
        months.columns.extend(widths(&[(i as u32 + 2, 75)]));
        let date = if i == 0 {
            "=FirstMonth".to_string()
        } else {
            format!("=EDATE({}3,1)", letters[i - 1])
        };
        let head = Style { number_format: Some("mmm yy".into()), ..header(Align::Right) };
        months.put(&format!("{col}3"), &date, head);
        for (row, label, first, next, format) in rows {
            let sum = matches!(row, 7 | 13);
            let style = if sum { total(format) } else { number(format) };
            let formula = if i == 0 { first } else { next };
            let prev = if i == 0 { "" } else { &letters[i - 1] };
            let formula = formula.replace("{col}", col).replace("{prev}", prev);
            months.put(&format!("A{row}"), label, if sum { total("General") } else { text() });
            months.put(&format!("{col}{row}"), &formula, style);
        }
    }

    let mut summary = Sheet { name: "Summary".into(), hide_gridlines: true, ..Sheet::default() };
    summary.columns = widths(&[(1, 243), (2, 117)]);
    summary.put("A1", "The first year", title());
    for (row, label, formula, format) in [
        (3, "Revenue", "=SUM(Months!B9:M9)", "$#,##0"),
        (4, "Profit", "=SUM(Months!B13:M13)", "$#,##0;-$#,##0"),
        (5, "Profit as a share of revenue", "=YearProfit/B3", "0.0%"),
        (6, "Members at the end", "=INDEX(Months!B7:M7,12)", "#,##0"),
        (
            7,
            "First profitable month",
            "=IFERROR(TEXT(INDEX(Months!B3:M3,MATCH(TRUE,INDEX(Months!B13:M13>0,0),0)),\"mmm yyyy\"),\"Not this year\")",
            "General",
        ),
        (
            8,
            "Cheapest channel",
            "=INDEX(Channels[Channel],MATCH(MIN(Channels[Cost per signup]),Channels[Cost per signup],0))",
            "General",
        ),
        (9, "Boxes sold", "=SUM(Months!B7:M7)", "#,##0"),
        (11, "Check: profit adds up", "=ROUND(YearProfit-Months!M14,2)=0", "General"),
        (
            12,
            "Check: members add up",
            "=ROUND(StartingMembers+SUM(Months!B5:M6)-B6,6)=0",
            "General",
        ),
    ] {
        summary.put(&format!("A{row}"), label, text());
        let style = Style { align: Some(Align::Right), ..number(format) };
        summary.put(&format!("B{row}"), formula, style);
    }
    book.names.push(Name {
        name: "YearProfit".into(),
        refers_to: "=Summary!$B$4".into(),
        sheet: None,
    });
    let name = |a1: &str| SeriesName::Cell(range("Months", a1));
    let mut profit = series(name("A14"), "Months", "B3:M3", "B14:M14", SAND);
    profit.second_axis = true;
    summary.charts.push(Chart {
        subtitle: Some("Thousands, by month & plan".into()),
        source: Some("a made-up plan.".into()),
        name: "Revenue and profit".into(),
        kind: ChartKind::Column,
        title: Some("Revenue grows every month, and profit follows".into()),
        alt: Some("Columns of monthly revenue with a line of profit so far.".into()),
        at: pos("D2"),
        size: (720, 340),
        series: vec![series(name("A9"), "Months", "B3:M3", "B9:M9", TEAL)],
        combo: Some((ChartKind::Line, vec![profit])),
        category_axis: Axis::default(),
        value_axis: dollars("Revenue"),
        second_axis: dollars("Profit so far"),
        legend: Legend::Bottom,
        only_visible: false,
    });
    let name = SeriesName::Cell(range("Inputs", "D14"));
    let mut signups = series(name, "Inputs", "A15:A18", "D15:D18", TEAL);
    signups.labels = true;
    summary.charts.push(Chart {
        subtitle: None,
        source: None,
        name: "Signups by channel".into(),
        kind: ChartKind::Bar,
        title: Some("Search brings the most signups".into()),
        alt: Some("Bars of monthly signups for each channel.".into()),
        at: pos("D21"),
        size: (720, 280),
        series: vec![signups],
        combo: None,
        category_axis: Axis::default(),
        value_axis: Axis::default(),
        second_axis: Axis::default(),
        legend: Legend::None,
        only_visible: false,
    });

    book.sheets = vec![summary, inputs, months];
    brand(&mut book);
    calculate(&mut book);
    book
}

/// Values, names and formulas that are easy to get wrong in the file.
pub fn edges() -> Book {
    let mut book = Book::default();
    let mut odd = Sheet { name: "Q1 '26 & <plan>".into(), ..Sheet::default() };
    for (i, typed) in [
        "=TEXT(2027,\"0\")",
        "=\"nan\"",
        "=\"TRUE\"",
        "=\"\"",
        "=\"a < b & \"\"c\"\"\"",
        "=1/0",
        "=NA()",
        "=1=1",
        "=1E-9/3",
        "=10^20/3",
        "=-0.1-0.2",
        "=\"  spaces  \"",
        "=IFERROR(1/0,\"n/a\")",
        "=\"é 表 🍵\"",
        "=XLOOKUP(2,C1:C3,D1:D3)",
        "=CONCAT(\"SUM(\",D1:D3,\"@\")",
        "=SUM(C1:C3*C1:C3)",
        "=INDEX(C1:C3,2)*2",
        "=SUM({1,2;3,4}*2)",
        "=SUM(Shares*2)",
        "=C1:C3*10",
    ]
    .into_iter()
    .enumerate()
    {
        odd.put(&format!("A{}", i + 1), typed, Style::default());
    }
    for (row, label) in [(1, "one"), (2, "two"), (3, "three")] {
        odd.put(&format!("C{row}"), &row.to_string(), Style::default());
        odd.put(&format!("D{row}"), label, Style::default());
        odd.put(&format!("E{row}"), &format!("=UPPER(D{row})"), Style::default());
        odd.put(&format!("F{row}"), &format!("=C{row}/4"), number("0.00"));
    }
    let error = CellValue::error(ErrorCode::NotAvailable);
    odd.cells.insert(pos("G1"), Cell { value: error, ..Cell::default() });
    odd.cells.insert(pos("G2"), Cell { value: CellValue::Bool(true), ..Cell::default() });
    let name = odd.name.clone();
    odd.charts.push(Chart {
        subtitle: None,
        source: None,
        name: "Labels from formulas".into(),
        kind: ChartKind::ColumnStacked,
        title: None,
        alt: None,
        at: pos("I2"),
        size: (480, 288),
        series: vec![series(SeriesName::Text("Q & A".into()), &name, "E1:E3", "F1:F3", TEAL)],
        combo: None,
        category_axis: Axis::default(),
        value_axis: Axis::default(),
        second_axis: Axis::default(),
        legend: Legend::Right,
        only_visible: false,
    });
    let mut dots = odd.charts[0].clone();
    dots.name = "Colored dots".into();
    dots.kind = ChartKind::Scatter;
    dots.at = pos("I18");
    dots.series[0].categories = Some(range(&name, "C1:C3"));
    odd.charts.push(dots);
    let refers_to = "='Q1 ''26 & <plan>'!$F$1:$F$3".into();
    book.names.push(Name { name: "Shares".into(), refers_to, sheet: None });
    book.sheets = vec![odd];
    calculate(&mut book);
    book
}

/// Fills in every formula's result, its array range and the cells it spills into.
/// Every way to lay out and dress a sheet: sizes, outlines, merges, lines, rules on what cells accept
/// and formats that follow values.
#[allow(dead_code)]
pub fn layout() -> Book {
    let mut plan = Sheet { name: "Plan".into(), freeze: Some(pos("B3")), ..Sheet::default() };
    plan.columns = widths(&[(1, 180)]);
    plan.columns.push(Band { first: 5, last: 6, level: 1, collapsed: true, ..Band::default() });
    plan.columns.push(Band { first: 8, last: 8, hidden: true, ..Band::default() });
    plan.rows = vec![
        Band { first: 1, last: 1, size: Some(40.0), ..Band::default() },
        Band { first: 4, last: 5, level: 1, ..Band::default() },
        Band { first: 6, last: 7, level: 2, ..Band::default() },
    ];
    plan.merges = vec!["A1:D1".parse().unwrap(), "A12:B13".parse().unwrap()];
    let middle = Style { align: Some(Align::Center), vertical: Some(Vertical::Middle), ..title() };
    plan.put("A1", "Harbor Tea Club, stock by week", middle.clone());
    let lines = [Line::Thin, Line::Medium, Line::Thick, Line::Dashed, Line::Dotted, Line::Double];
    for (i, (line, name)) in
        (3..).zip(lines.into_iter().zip(["Green", "Black", "White", "Mint", "Oat", "Rye"]))
    {
        let side = Some((line, RULE));
        let boxed = Border { top: side, right: side, bottom: side, left: side };
        plan.put(&format!("A{i}"), name, Style { border: boxed, strike: i == 8, ..text() });
        plan.put(&format!("B{i}"), &(i * 7 % 11).to_string(), input("#,##0"));
        plan.put(&format!("C{i}"), &format!("=B{i}*2"), Style { underline: true, ..number("0") });
        plan.put(&format!("D{i}"), "46400", number("yyyy-mm-dd"));
        plan.put(&format!("E{i}"), "Low", text());
    }
    plan.put("A12", "Two rows and two columns.", Style { wrap: true, ..middle });

    let when =
        |op, value: Operand, to: Option<f64>| Comparison { op, value, to: to.map(Operand::Number) };
    let rules = [
        ("B3:B5", ValidationRule::Integer(when(Op::Between, Operand::Number(0.0), Some(20.0)))),
        (
            "B6:B8",
            ValidationRule::Decimal(when(
                Op::GreaterOrEqual,
                Operand::Text("=$B$3-1E3".into()),
                None,
            )),
        ),
        (
            "D3:D8",
            ValidationRule::Date(when(Op::Greater, Operand::Text("2026-12-31".into()), None)),
        ),
        ("A3:A5", ValidationRule::TextLength(when(Op::Less, Operand::Number(40.0), None))),
        ("A6:A8", ValidationRule::Formula("=LEN(TRIM(A6))>0".into())),
        ("E3:E5", ValidationRule::List(vec!["Low".into(), "Say \"high\"".into()])),
        ("E6:E8", ValidationRule::Source("=Levels".into())),
    ];
    plan.validation = rules
        .into_iter()
        .map(|(range, rule)| Validation {
            range: range.parse().unwrap(),
            rule,
            message: Some("Use a value from the plan.".into()),
            allow_blank: false,
        })
        .collect();
    let warn =
        Style { color: Some(0x9B1C1C), fill: Some(0xFDECEC), bold: true, ..Style::default() };
    let boxed = Border { bottom: Some((Line::Double, RULE)), ..Border::default() };
    let rules = [
        ("B3:B8", ConditionalRule::Cell(when(Op::Less, Operand::Number(3.0), None), warn.clone())),
        ("E3:E8", ConditionalRule::Cell(when(Op::Equal, Operand::Text("Low".into()), None), warn)),
        (
            "A3:A8",
            ConditionalRule::Formula(
                "=$B3>Lists!$B$1".into(),
                Style { border: boxed, ..Style::default() },
            ),
        ),
        (
            "C3:C8",
            ConditionalRule::ColorScale(vec![
                (ScaleAt::Lowest, 0xFFFFFF),
                (ScaleAt::Highest, TEAL),
            ]),
        ),
        (
            "C3:C8",
            ConditionalRule::ColorScale(vec![
                (ScaleAt::Number(0.0), 0xFFFFFF),
                (ScaleAt::Percentile(50.0), SAND),
                (ScaleAt::Highest, TEAL),
            ]),
        ),
        ("B3:B8", ConditionalRule::DataBar(TEAL)),
        ("C3:C5", ConditionalRule::Icons { set: IconSet::Arrows3, reverse: true }),
        ("C6:C8", ConditionalRule::Icons { set: IconSet::Ratings5, reverse: false }),
    ];
    plan.conditional = rules
        .into_iter()
        .map(|(range, rule)| Conditional { range: range.parse().unwrap(), rule })
        .collect();

    let mut lists = Sheet { name: "Lists".into(), hidden: true, ..Sheet::default() };
    lists.put("A1", "Low", text()).put("A2", "High", text()).put("B1", "5", text());
    let levels = Name { name: "Levels".into(), refers_to: "=Lists!$A$1:$A$2".into(), sheet: None };
    let mut book = Book {
        font: Some(("Arial".into(), 10.0)),
        column_width: Some(96.0),
        row_height: Some(24.0),
        // The first sheet is hidden, so the file has to open on the second.
        sheets: vec![lists, plan],
        names: vec![levels],
        ..Book::default()
    };
    calculate(&mut book);
    book
}

fn calculate(book: &mut Book) {
    let mut workbook = Model::new_empty("book", "en", "UTC", "en").unwrap().workbook;
    for table in book.sheets.iter().flat_map(|s| s.tables.iter().map(move |t| (s, t))) {
        let (sheet, table) = table;
        workbook.tables.insert(table.name.clone(), engine_table(&sheet.name, table));
    }
    let mut model = Model::from_workbook(workbook, "en").unwrap();
    for (i, sheet) in book.sheets.iter().enumerate() {
        if i > 0 {
            model.add_sheet(&sheet.name).unwrap();
        } else {
            model.rename_sheet_by_index(0, &sheet.name).unwrap();
        }
    }
    for name in &book.names {
        model.new_defined_name(&name.name, None, name.refers_to.trim_start_matches('=')).unwrap();
    }
    for (i, sheet) in (0..).zip(&book.sheets) {
        for (at, cell) in &sheet.cells {
            let (row, col) = (at.row as i32, at.col as i32);
            if let Some(formula) = &cell.formula {
                // IronCalc reads the stored form of a reference to the formula's own row.
                let text = formula.replace("[@Signups]", "[@[Signups]]");
                let text = text.replace("[@[", "Channels[[#This Row],[");
                model.set_user_input(i, row, col, text).unwrap();
                continue;
            }
            match &cell.value {
                CellValue::Blank => {}
                CellValue::Number(n) => model.update_cell_with_number(i, row, col, *n).unwrap(),
                CellValue::Text(t) => model.update_cell_with_text(i, row, col, t).unwrap(),
                CellValue::Bool(b) => model.update_cell_with_bool(i, row, col, *b).unwrap(),
                CellValue::Error { error } => {
                    model.set_user_input(i, row, col, error.to_string()).unwrap()
                }
            }
        }
    }
    model.evaluate();

    for (sheet, data) in book.sheets.iter_mut().zip(&model.workbook.worksheets) {
        for (row, col, cell) in data.sheet_data.cells() {
            let at = CellPos::new(row as u32, col as u32);
            match cell.as_ref() {
                ic::Cell::CellFormula { v, .. } => {
                    sheet.cells.get_mut(&at).unwrap().value = result(v);
                }
                ic::Cell::ArrayFormula { v, r: (width, height), kind, .. } => {
                    let end = CellPos::new(at.row + *height as u32 - 1, at.col + *width as u32 - 1);
                    let (range, dynamic) = (CellRange::new(at, end), *kind == ArrayKind::Dynamic);
                    let cell = sheet.cells.get_mut(&at).unwrap();
                    (cell.value, cell.array) = (result(v), Some(ArrayFormula { range, dynamic }));
                }
                ic::Cell::SpillCell { v, .. } => {
                    let value = match v {
                        SpillValue::Number(n) => CellValue::Number(*n),
                        SpillValue::Text(t) => CellValue::Text(t.clone()),
                        SpillValue::Boolean(b) => CellValue::Bool(*b),
                        SpillValue::Error(e) => error(e),
                    };
                    sheet.cells.insert(at, Cell { value, ..Cell::default() });
                }
                _ => {}
            }
        }
    }
}

fn result(value: &FormulaValue) -> CellValue {
    match value {
        FormulaValue::Number(n) => CellValue::Number(*n),
        FormulaValue::Text(t) => CellValue::Text(t.clone()),
        FormulaValue::Boolean(b) => CellValue::Bool(*b),
        FormulaValue::Error { ei: Error::ERROR | Error::NIMPL, d } => panic!("{}: {}", d.o, d.m),
        FormulaValue::Error { ei, .. } => error(ei),
        FormulaValue::Unevaluated => panic!("a formula was not calculated"),
    }
}

fn error(error: &Error) -> CellValue {
    CellValue::error(ErrorCode::parse(&error.to_string()).unwrap())
}

fn engine_table(sheet: &str, table: &Table) -> ic::Table {
    ic::Table {
        name: table.name.clone(),
        display_name: table.name.clone(),
        sheet_name: sheet.into(),
        reference: table.range.to_string(),
        totals_row_count: table.totals.into(),
        header_row_count: 1,
        header_row_dxf_id: None,
        data_dxf_id: None,
        totals_row_dxf_id: None,
        columns: (1..)
            .zip(&table.columns)
            .map(|(id, column)| ic::TableColumn {
                id,
                name: column.clone(),
                ..ic::TableColumn::default()
            })
            .collect(),
        style_info: ic::TableStyleInfo::default(),
        has_filters: true,
    }
}
