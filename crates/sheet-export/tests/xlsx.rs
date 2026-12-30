//! What the written file holds, part by part, and what the writer refuses.

mod support;

use std::io::{Cursor, Read};

use sheet_export::{
    ArrayFormula, Band, Book, Cell, ChartKind, Comment, Conditional, ConditionalRule, ExportError,
    Name, ScaleAt, SeriesName, Sheet, Style, Table, Validation, ValidationRule, check_conditional,
    check_validation, write_xlsx,
};
use sheet_model::files::{Comparison, Op, Operand};
use sheet_model::{CellValue, ErrorCode};
use support::pos;

fn part(file: &[u8], name: &str) -> String {
    let mut package = zip::ZipArchive::new(Cursor::new(file)).unwrap();
    let mut text = String::new();
    package.by_name(name).unwrap().read_to_string(&mut text).unwrap();
    text
}

fn book(cells: &[(&str, Cell)]) -> Book {
    let cells = cells.iter().map(|(at, cell)| (pos(at), cell.clone())).collect();
    Book {
        sheets: vec![Sheet { name: "Sheet1".into(), cells, ..Sheet::default() }],
        ..Book::default()
    }
}

fn typed(value: CellValue) -> Cell {
    Cell { value, ..Cell::default() }
}

fn text(text: &str) -> Cell {
    typed(CellValue::Text(text.into()))
}

fn formula(text: &str, value: CellValue) -> Cell {
    Cell { value, formula: Some(text.into()), ..Cell::default() }
}

fn sheet1(cells: &[(&str, Cell)]) -> String {
    part(&write_xlsx(&book(cells)).unwrap(), "xl/worksheets/sheet1.xml")
}

#[test]
fn text_results_stay_text() {
    for result in ["2027", "nan", "inf", "TRUE", "#N/A", "", " x ", "\u{E000}", "a<b"] {
        let xml = sheet1(&[("A1", formula("=B1", CellValue::Text(result.into())))]);
        let held = result.replace('<', "&lt;");
        let want = format!("<c r=\"A1\" t=\"str\"><f>B1</f><v>{held}</v></c>");
        assert!(xml.contains(&want), "{result:?}: {xml}");
    }
}

#[test]
fn numbers_that_excel_cannot_hold_become_errors() {
    let xml = sheet1(&[
        ("A1", formula("=B1", CellValue::Number(f64::NAN))),
        ("A2", typed(CellValue::Number(f64::INFINITY))),
        ("A3", formula("=B1", CellValue::Number(1e-300))),
    ]);
    assert!(xml.contains("<c r=\"A1\" t=\"e\"><f>B1</f><v>#NUM!</v></c>"), "{xml}");
    assert!(xml.contains("<c r=\"A2\" t=\"e\"><v>#NUM!</v></c>"), "{xml}");
    assert!(xml.contains("<v>1e-300</v>"), "{xml}");
}

#[test]
fn formulas_on_ranges_are_marked_as_arrays() {
    let xml = sheet1(&[
        ("A1", formula("=SUM(C1:C3*C1:C3)", CellValue::Number(14.0))),
        ("A2", formula("=SUM(C1:C3)", CellValue::Number(6.0))),
    ]);
    assert!(xml.contains("<c r=\"A1\" cm=\"1\"><f t=\"array\" ref=\"A1\">"), "{xml}");
    assert!(xml.contains("<c r=\"A2\"><f>SUM(C1:C3)</f><v>6</v></c>"), "{xml}");
}

#[test]
fn formulas_are_written_the_way_excel_stores_them() {
    let one = CellValue::Number(1.0);
    for (typed, stored) in [
        ("={1,2,3}", "{1,2,3}"),
        ("={1,2}+{3,4}", "{1,2}+{3,4}"),
        ("=@C1:C9*2", "_xlfn.SINGLE(C1:C9)*2"),
        ("=SUM(C1#)", "SUM(_xlfn.ANCHORARRAY(C1))"),
        ("=LET(x,1,x+1)", "_xlfn.LET(_xlpm.x,1,_xlpm.x+1)"),
        ("=SUM(Jobs['#Units])+DAYS(A1,B1)", "SUM(Jobs['#Units])+_xlfn.DAYS(A1,B1)"),
        ("=SUM(Jobs[Size \"])+DAYS(A1,B1)", "SUM(Jobs[Size \"])+_xlfn.DAYS(A1,B1)"),
        ("=NET_DAYS(A1,B1)+my_sort(A1)", "NET_DAYS(A1,B1)+my_sort(A1)"),
        ("=SUM(Jobs[DAYS(net)])", "SUM(Jobs[DAYS(net)])"),
        ("=\"_xlfn.\"&DAYS(A1,B1)", "\"_xlfn.\"&amp;_xlfn.DAYS(A1,B1)"),
    ] {
        let xml = sheet1(&[("A1", formula(typed, one.clone()))]);
        assert!(xml.contains(&format!(">{stored}</f>")), "{typed}: {xml}");
    }
}

#[test]
fn a_names_formula_carries_the_prefixes_of_newer_functions() {
    let mut book = book(&[("A1", typed(CellValue::Number(1.0)))]);
    for (name, refers_to) in [
        ("Look", "=XLOOKUP(1,Sheet1!$A$1:$A$2,Sheet1!$B$1:$B$2)"),
        ("Odd", "=LEN(\"_x0041_&\")"),
        ("Trimmed", "=Sheet1!$A$1:.$A$9"),
    ] {
        book.names.push(Name { name: name.into(), refers_to: refers_to.into(), sheet: None });
    }
    let xml = part(&write_xlsx(&book).unwrap(), "xl/workbook.xml");
    assert!(xml.contains("<definedName name=\"Look\">_xlfn.XLOOKUP(1,Sheet1!$A$1"), "{xml}");
    assert!(xml.contains(">LEN(\"_x005F_x0041_&amp;\")<"), "{xml}");
    assert!(xml.contains(">_xlfn._TRO_TRAILING(Sheet1!$A$1:$A$9)<"), "{xml}");
}

#[test]
fn a_fixed_array_formula_stays_fixed() {
    let mut cell = formula("=SEQUENCE(5)", CellValue::Number(1.0));
    cell.array = Some(ArrayFormula { range: "A1:A3".parse().unwrap(), dynamic: false });
    let xml = sheet1(&[("A1", cell)]);
    assert!(xml.contains("<c r=\"A1\"><f t=\"array\" ref=\"A1:A3\">_xlfn.SEQUENCE(5)"), "{xml}");
}

#[test]
fn a_result_longer_than_a_cell_is_refused() {
    let long = book(&[("A1", formula("=REPT(\"x\",40000)", CellValue::Text("x".repeat(40_000))))]);
    assert!(matches!(write_xlsx(&long), Err(ExportError::TextTooLong { at, .. }) if at == "A1"));
}

#[test]
fn a_spilled_formula_keeps_the_values_it_filled() {
    let file = write_xlsx(&support::edges()).unwrap();
    let xml = part(&file, "xl/worksheets/sheet1.xml");
    assert!(xml.contains("<f t=\"array\" ref=\"A21:A23\">C1:C3*10</f><v>10</v>"), "{xml}");
    assert!(xml.contains("<c r=\"A23\"><v>30</v></c>"), "{xml}");
}

#[test]
fn charts_point_at_cells_and_carry_their_calculated_values() {
    let file = write_xlsx(&support::model()).unwrap();
    let combo = part(&file, "xl/charts/chart1.xml");
    assert!(combo.contains("<c:f>Months!$B$9:$M$9</c:f><c:numCache>"), "{combo}");
    assert!(combo.contains("<c:pt idx=\"0\"><c:v>34944</c:v></c:pt>"), "{combo}");
    assert!(combo.contains("<c:formatCode>mmm yy</c:formatCode>"), "{combo}");
    assert!(combo.contains("<c:barChart>") && combo.contains("<c:lineChart>"), "{combo}");
    assert!(combo.contains("<a:t>Profit so far</a:t>"), "{combo}");
    assert!(!combo.contains("<c:ptCount val=\"0\"/>"), "{combo}");

    let edges = write_xlsx(&support::edges()).unwrap();
    let chart = part(&edges, "xl/charts/chart1.xml");
    assert!(chart.contains("<c:cat><c:strRef>"), "{chart}");
    assert!(chart.contains("<c:v>TWO</c:v>"), "{chart}");
}

#[test]
fn a_table_carries_its_formulas_and_totals() {
    let file = write_xlsx(&support::model()).unwrap();
    let table = part(&file, "xl/tables/table1.xml");
    assert!(table.contains("ref=\"A14:E19\" totalsRowCount=\"1\""), "{table}");
    assert!(table.contains("<calculatedColumnFormula>Channels[[#This Row],[Signups]]/"), "{table}");
    let inputs = part(&file, "xl/worksheets/sheet2.xml");
    assert!(inputs.contains("<f>SUBTOTAL(109,Channels[Signups])</f><v>310</v>"), "{inputs}");
}

fn table_part(total: Cell, header: &str) -> Result<String, ExportError> {
    let one = typed(CellValue::Number(1.0));
    let mut book = book(&[("A1", text("Units [box]")), ("A2", one), ("A3", total)]);
    book.sheets[0].tables.push(Table {
        name: "Orders".into(),
        range: "A1:A3".parse().unwrap(),
        columns: vec![header.into()],
        totals: true,
        banded: true,
        filters: Vec::new(),
    });
    Ok(part(&write_xlsx(&book)?, "xl/tables/table1.xml"))
}

#[test]
fn totals_are_read_from_their_cells() {
    let one = CellValue::Number(1.0);
    for (total, want) in [
        (formula("=SUBTOTAL(101,Orders[Units '[box']])", one.clone()), "=\"average\""),
        (formula("=MAX(Orders[Units '[box']])*2", one.clone()), "=\"custom\""),
        (text("Total"), "Label=\"Total\""),
        (typed(CellValue::Blank), "name=\"Units [box]\"/>"),
        // Excel repairs a table with a plain value among its totals, so each is a formula.
        (typed(one), "=\"custom\"><totalsRowFormula>1</totalsRowFormula>"),
        (typed(CellValue::Number(-2.5)), "=\"custom\"><totalsRowFormula>-2.5</totalsRowFormula>"),
        // Excel reads 15 digits of a number in a formula.
        (
            typed(CellValue::Number(12_345_678_901_234_568.0)),
            "<totalsRowFormula>12345678901234600-32</totalsRowFormula>",
        ),
        (typed(CellValue::Bool(true)), "=\"custom\"><totalsRowFormula>TRUE</totalsRowFormula>"),
        (
            typed(CellValue::error(ErrorCode::NotAvailable)),
            "=\"custom\"><totalsRowFormula>#N/A</totalsRowFormula>",
        ),
    ] {
        let xml = table_part(total, "Units [box]").unwrap();
        assert!(xml.contains(want), "{want}: {xml}");
    }
}

#[test]
fn a_fixed_total_is_a_formula_in_its_cell_as_well() {
    let mut book = book(&[
        ("A1", text("Units")),
        ("A2", typed(CellValue::Number(3.0))),
        ("A3", typed(CellValue::Number(3.0))),
        ("B3", typed(CellValue::Number(4.0))),
    ]);
    book.sheets[0].tables.push(Table {
        name: "Orders".into(),
        range: "A1:A3".parse().unwrap(),
        columns: vec!["Units".into()],
        totals: true,
        banded: false,
        filters: Vec::new(),
    });
    let sheet = part(&write_xlsx(&book).unwrap(), "xl/worksheets/sheet1.xml");
    assert_eq!(sheet.matches("<f>").count(), 1, "{sheet}");
    assert!(sheet.contains("<f>3</f><v>3</v>"), "{sheet}");
}

#[test]
fn a_table_that_excel_would_repair_is_refused() {
    assert!(matches!(
        table_part(text("Total"), "Units"),
        Err(ExportError::TableHeader { at, .. }) if at == "A1"
    ));
}

#[test]
fn a_table_needs_a_row_of_data() {
    let mut book = book(&[("A1", text("Units")), ("A2", text("Total"))]);
    book.sheets[0].tables.push(Table {
        name: "Orders".into(),
        range: "A1:A2".parse().unwrap(),
        columns: vec!["Units".into()],
        totals: true,
        banded: false,
        filters: Vec::new(),
    });
    assert!(matches!(write_xlsx(&book), Err(ExportError::TableRows { .. })));
}

#[test]
fn a_calculated_column_keeps_its_array_mark() {
    let column = |text: &str| {
        let sum = formula(text, CellValue::Number(1.0));
        let one = typed(CellValue::Number(1.0));
        let mut book = book(&[
            ("A1", self::text("p@q")),
            ("B1", self::text("V")),
            ("A2", one.clone()),
            ("A3", one),
            ("B2", sum.clone()),
            ("B3", sum),
        ]);
        book.sheets[0].tables.push(Table {
            name: "Orders".into(),
            range: "A1:B3".parse().unwrap(),
            columns: vec!["p@q".into(), "V".into()],
            totals: false,
            banded: false,
            filters: Vec::new(),
        });
        part(&write_xlsx(&book).unwrap(), "xl/tables/table1.xml")
    };
    let marked = "<calculatedColumnFormula array=\"1\">SUM($D$1:$D$3*2)<";
    assert!(column("=SUM($D$1:$D$3*2)").contains(marked));
    assert!(column("=SUM($D$1:$D$3)").contains("<calculatedColumnFormula>SUM("));
    // The writer would change the `@` of this name, so the column has no formula of its own.
    assert!(!column("=[@[p@q]]*2").contains("calculatedColumnFormula"));
}

#[test]
fn every_axis_in_a_chart_is_used() {
    let draw = |main: bool, over: bool, kind: ChartKind| {
        let mut book = support::model();
        let chart = &mut book.sheets[0].charts[0];
        chart.kind = kind;
        chart.series[0].second_axis = main;
        chart.combo.as_mut().unwrap().1[0].second_axis = over;
        write_xlsx(&book).map(|file| part(&file, "xl/charts/chart1.xml"))
    };
    for (main, over, axes) in
        [(false, true, 4), (true, false, 4), (true, true, 2), (false, false, 2)]
    {
        let xml = draw(main, over, ChartKind::Column).unwrap();
        let ids: Vec<&str> =
            xml.split("<c:axId val=\"").skip(1).map(|s| s.split('"').next().unwrap()).collect();
        // Once where a plot uses it and once where it is defined; plots may share a pair.
        assert!(
            ids.iter().all(|id| ids.iter().filter(|other| *other == id).count() > 1),
            "{ids:?}"
        );
        assert_eq!(ids.iter().collect::<std::collections::HashSet<_>>().len(), axes);
        assert_eq!(xml.contains("<a:t>Profit so far</a:t>"), main || over);
    }
    for kind in [ChartKind::Bar, ChartKind::Pie, ChartKind::Scatter] {
        assert!(matches!(draw(false, true, kind), Err(ExportError::ChartMix { .. })));
    }
}

#[test]
fn a_formula_that_cannot_be_read_is_refused() {
    let book = book(&[("B2", formula("=SUM(", CellValue::error(ErrorCode::Unreadable)))]);
    assert!(matches!(write_xlsx(&book), Err(ExportError::Unreadable { at, .. }) if at == "B2"));
}

#[test]
fn a_charts_words_stay_words() {
    let mut book = support::model();
    let chart = &mut book.sheets[0].charts[0];
    chart.title = Some("Plan!A1".into());
    chart.value_axis.title = Some("=(x)".into());
    chart.series[0].name = SeriesName::Text("Costs!B2:B3 & more".into());
    chart.alt = Some("é".repeat(300));
    let file = write_xlsx(&book).unwrap();
    let xml = part(&file, "xl/charts/chart1.xml");
    for text in ["<a:t>Plan!A1</a:t>", "<a:t>=(x)</a:t>", "<c:v>Costs!B2:B3 &amp; more</c:v>"] {
        assert!(xml.contains(text), "{text}: {xml}");
    }
    let drawing = part(&file, "xl/drawings/drawing1.xml");
    assert!(drawing.contains(&format!("descr=\"{}…\"", "é".repeat(254))), "{drawing}");
}

#[test]
fn a_chart_on_a_missing_sheet_is_refused() {
    let mut book = support::model();
    book.sheets.retain(|sheet| sheet.name != "Months");
    assert!(matches!(
        write_xlsx(&book),
        Err(ExportError::ChartSheet { sheet, .. }) if sheet == "Months"
    ));
}

#[test]
fn a_workbook_needs_a_sheet() {
    assert!(matches!(write_xlsx(&Book::default()), Err(ExportError::NoSheets)));
}

#[test]
fn styles_and_comments_are_written() {
    let mut book = book(&[("A1", typed(CellValue::Number(0.5)))]);
    let cell = book.sheets[0].cells.get_mut(&pos("A1")).unwrap();
    cell.style = Style { number_format: Some("0.0%".into()), bold: true, ..Style::default() };
    let own = Comment { author: "Sam".into(), text: "A made-up source.".into(), at: None };
    cell.comments.push(own);
    let file = write_xlsx(&book).unwrap();
    assert!(part(&file, "xl/styles.xml").contains("formatCode=\"0.0%\""));
    assert!(part(&file, "xl/comments1.xml").contains("A made-up source."));
}

#[test]
fn a_name_with_an_unfinished_formula_is_refused() {
    let mut book = book(&[("A1", typed(CellValue::Number(1.0)))]);
    book.names.push(Name { name: "Rate".into(), refers_to: "=SUM(".into(), sheet: None });
    assert!(matches!(write_xlsx(&book), Err(ExportError::Name { name }) if name == "Rate"));
}

#[test]
fn the_slices_of_a_pie_differ_in_colour() {
    let mut book = support::model();
    let chart = &mut book.sheets[0].charts[1];
    chart.kind = ChartKind::Pie;
    chart.series[0].color = Some(0x0F766E);
    let xml = part(&write_xlsx(&book).unwrap(), "xl/charts/chart2.xml");
    assert!(xml.contains("<c:varyColors val=\"1\"/>") && !xml.contains("0F766E"), "{xml}");
}

#[test]
fn a_sheet_keeps_its_layout() {
    let file = write_xlsx(&support::layout()).unwrap();
    let sheet = part(&file, "xl/worksheets/sheet2.xml");
    for expected in [
        "<mergeCells count=\"2\"><mergeCell ref=\"A1:D1\"/><mergeCell ref=\"A12:B13\"/>",
        "<pane xSplit=\"1\" ySplit=\"2\" topLeftCell=\"B3\"",
        "outlineLevelRow=\"2\" outlineLevelCol=\"1\"",
        " ht=\"30\" customHeight=\"1\"><c r=\"A1\"",
        "type=\"list\" showInputMessage=\"1\" showErrorMessage=\"1\"",
        "<formula1>Levels</formula1>",
        "<formula1>\"Low,Say \"\"high\"\"\"</formula1>",
        "<formula1>46387</formula1>",
        "<formula1>$B$3-1E3</formula1>",
        "<formula>\"Low\"</formula>",
        "<formula>$B3&gt;Lists!$B$1</formula>",
    ] {
        assert!(sheet.contains(expected), "{expected} is not in {sheet}");
    }
    let workbook = part(&file, "xl/workbook.xml");
    assert!(workbook.contains("name=\"Lists\" sheetId=\"1\" state=\"hidden\""), "{workbook}");
    assert!(workbook.contains("activeTab=\"1\""), "{workbook}");
    assert!(workbook.contains("Plan!$1:$2"), "{workbook}");
}

#[test]
fn a_rule_excel_cannot_hold_is_refused() {
    let mut book = support::model();
    let table = book.sheets.iter().flat_map(|s| &s.tables).next().unwrap().name.clone();
    let range = "A1:A9".parse().unwrap();
    let list = |texts: &[&str]| ValidationRule::List(texts.iter().map(|t| t.to_string()).collect());
    for rule in [
        ValidationRule::Source(format!("={table}")),
        ValidationRule::Source(format!("={table}[Any]")),
        ValidationRule::Formula("=OR(A1={1,2})".into()),
        ValidationRule::Formula("=A1>".into()),
        ValidationRule::Formula(format!("=A1<>\"{}\"", "x".repeat(250))),
        list(&["Yes, please", "No"]),
        list(&["x".repeat(200).as_str(), "y".repeat(60).as_str()]),
    ] {
        let one = Validation { range, rule, message: None, allow_blank: true };
        assert!(check_validation(&one, &book).is_some(), "{one:?}");
        book.sheets[0].validation = vec![one];
        assert!(matches!(write_xlsx(&book), Err(ExportError::Rule { .. })));
    }
    let one = Validation { range, rule: list(&["Yes", "No"]), message: None, allow_blank: true };
    assert_eq!(check_validation(&one, &book), None);
    book.sheets[0].validation = vec![one.clone(), one];
    assert!(matches!(write_xlsx(&book), Err(ExportError::Rule { .. })));
}

#[test]
fn a_merge_excel_cannot_hold_is_refused() {
    for merges in [vec!["A1:A1"], vec!["A1:B2", "B2:C3"], vec!["A1:B1048576"]] {
        let mut book = book(&[]);
        book.sheets[0].merges = merges.iter().map(|range| range.parse().unwrap()).collect();
        assert!(matches!(write_xlsx(&book), Err(ExportError::Merge { .. })), "{merges:?}");
    }
    let mut spilled = formula("=SEQUENCE(3)", CellValue::Number(1.0));
    spilled.array = Some(ArrayFormula { range: "A1:A3".parse().unwrap(), dynamic: true });
    let mut book = book(&[("A1", spilled)]);
    book.sheets[0].merges = vec!["A2:B2".parse().unwrap()];
    assert!(matches!(write_xlsx(&book), Err(ExportError::Merge { .. })));
}

#[test]
fn a_colour_scale_runs_from_low_to_high() {
    let book = book(&[]);
    for stops in [
        vec![(ScaleAt::Highest, 1), (ScaleAt::Lowest, 2)],
        vec![(ScaleAt::Percentile(150.0), 1), (ScaleAt::Highest, 2)],
        vec![(ScaleAt::Lowest, 1), (ScaleAt::Highest, 2), (ScaleAt::Highest, 3)],
        vec![(ScaleAt::Lowest, 1)],
    ] {
        let rule = ConditionalRule::ColorScale(stops);
        let one = Conditional { range: "A1:A9".parse().unwrap(), rule };
        assert!(check_conditional(&one, &book).is_some(), "{one:?}");
    }
}

#[test]
fn a_format_can_compare_dates_and_call_a_function_named_like_a_table() {
    let mut book = support::model();
    book.sheets.iter_mut().flat_map(|s| &mut s.tables).for_each(|t| t.name = "Rate".into());
    let late = Comparison { op: Op::Greater, value: Operand::Text("2026-12-31".into()), to: None };
    book.sheets[0].conditional = [
        ConditionalRule::Cell(late, Style::default()),
        ConditionalRule::Formula("=RATE(1,2,3)>0.05".into(), Style::default()),
    ]
    .map(|rule| Conditional { range: "A1:A9".parse().unwrap(), rule })
    .into();
    assert!(book.sheets[0].conditional.iter().all(|one| check_conditional(one, &book).is_none()));
    let mut out = self::book(&[]);
    out.sheets[0].conditional = book.sheets[0].conditional.clone();
    let sheet = part(&write_xlsx(&out).unwrap(), "xl/worksheets/sheet1.xml");
    assert!(sheet.contains("<formula>46387</formula>"), "{sheet}");
}

#[test]
fn cells_take_the_font_of_the_workbook_and_the_style_of_their_merge() {
    let mut first = text("Title");
    first.style.bold = true;
    let mut book = book(&[("A1", first), ("B1", text("Covered")), ("C1", text("Beside"))]);
    book.font = Some(("Arial".into(), 10.0));
    book.sheets[0].merges = vec!["A1:B1".parse().unwrap()];
    let file = write_xlsx(&book).unwrap();
    assert!(!part(&file, "xl/styles.xml").contains("Calibri"));
    let sheet = part(&file, "xl/worksheets/sheet1.xml");
    for cell in ["<c r=\"A1\" s=\"1\"", "<c r=\"B1\" s=\"1\"", "<c r=\"C1\" t="] {
        assert!(sheet.contains(cell), "{cell} is not in {sheet}");
    }
}

#[test]
fn hiding_every_row_below_keeps_the_file_small() {
    let mut book = book(&[("A2", text("Last"))]);
    let hidden = Band { first: 4, last: 1_048_576, hidden: true, ..Band::default() };
    let sized = Band { first: 3, last: 3, size: Some(20.0), ..Band::default() };
    book.sheets[0].rows = vec![sized, hidden];
    let sheet = part(&write_xlsx(&book).unwrap(), "xl/worksheets/sheet1.xml");
    assert!(sheet.contains("zeroHeight=\"1\""), "{}", &sheet[..2000]);
    for row in 1..=3 {
        let start = sheet.find(&format!("<row r=\"{row}\"")).unwrap();
        let tag = sheet[start..].split('>').next().unwrap();
        assert!(tag.contains("customHeight=\"1\"") && !tag.contains("hidden"), "{tag}");
    }
    assert!(sheet.len() < 2_000_000);

    let outline = Band { first: 4, last: 1_048_576, level: 1, ..Band::default() };
    book.sheets[0].rows = vec![outline];
    assert!(part(&write_xlsx(&book).unwrap(), "xl/worksheets/sheet1.xml").len() < 2_000_000);

    book.sheets[0].cells.insert(pos("A15000"), text("Far down"));
    book.sheets[0].rows =
        vec![Band { first: 15_001, last: 1_048_576, hidden: true, ..Band::default() }];
    let sheet = part(&write_xlsx(&book).unwrap(), "xl/worksheets/sheet1.xml");
    assert!(sheet.contains("zeroHeight=\"1\""));
}

#[test]
fn charts_and_menus_wear_the_brand() {
    let mut book = support::model();
    book.font = Some(("Georgia".into(), 10.0));
    let chart = &mut book.sheets[0].charts[1];
    chart.kind = ChartKind::Pie;
    chart.title = None;
    chart.subtitle = Some("Only a smaller line".into());
    chart.series[0].points = vec![Some(0x112233), Some(0x445566)];
    chart.value_axis.max = Some(40.0);
    let file = write_xlsx(&book).unwrap();
    let first = part(&file, "xl/charts/chart1.xml");
    for expected in [
        "sz=\"1200\" b=\"1\"",
        "<a:t>Thousands, by month &amp; plan</a:t></a:r></a:p><a:p>",
        "<a:t>Source: a made-up plan.</a:t></a:r></a:p></c:rich>",
        "<c:gapWidth val=\"60\"/>",
        "<a:latin typeface=\"Calibri\"",
        "<c:plotVisOnly",
    ] {
        assert_eq!(first.contains(expected), expected != "<c:plotVisOnly", "{expected}: {first}");
    }
    let second = part(&file, "xl/charts/chart2.xml");
    assert_eq!(second.matches("<c:dPt>").count(), 2, "{second}");
    assert!(
        second
            .contains("<c:rich><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:defRPr sz=\"900\" b=\"0\">"),
        "{second}"
    );
    let theme = part(&file, "xl/theme/theme1.xml");
    assert!(theme.contains("<a:accent1><a:srgbClr val=\"0F766E\"/></a:accent1>"), "{theme}");
    assert!(theme.contains("<a:minorFont><a:latin typeface=\"Georgia\""), "{theme}");
}
