//! Which pivots become PivotTables of Excel, and what the file then holds.

#[path = "support/folder.rs"]
mod folder;

use std::io::{Cursor, Read};
use std::path::Path;

use sheet_export::{Export, PivotTable, check_pivot, write_xlsx};
use sheet_model::CellValue;
use sheet_model::book::Files;

fn fixture() -> Files {
    folder::read(Path::new("tests/books/native-pivots.sheet"))
}

/// The fixture with some files changed, by a text in each and what stands there instead.
fn changed(changes: &[(&str, &str, &str)]) -> Export {
    let mut files = fixture();
    for (path, from, to) in changes {
        let text = files.get_mut(*path).unwrap();
        assert!(text.contains(from), "{path} has no {from:?}");
        *text = text.replacen(from, to, 1);
    }
    folder::live(&files)
}

fn natives(export: &Export) -> Vec<&PivotTable> {
    export.book.sheets.iter().flat_map(|sheet| &sheet.pivots).collect()
}

fn is_native(export: &Export, name: &str) -> bool {
    let is_told = export.notes.iter().any(|note| {
        note.starts_with(&format!("The pivot {name} at")) && note.contains("is a PivotTable")
    });
    let is_there = natives(export).iter().any(|pivot| pivot.name == name);
    // One that is none is a table still, so that nothing is lost.
    let tables = export.book.sheets.iter().flat_map(|sheet| &sheet.tables);
    assert_eq!(is_there, tables.filter(|table| table.name == name).count() == 0, "{name}");
    assert_eq!(is_told, is_there, "{:?}", export.notes);
    is_there
}

fn parts(file: &[u8]) -> Vec<(String, String)> {
    let mut package = zip::ZipArchive::new(Cursor::new(file)).unwrap();
    let mut out = Vec::new();
    for i in 0..package.len() {
        let mut part = package.by_index(i).unwrap();
        let mut text = String::new();
        part.read_to_string(&mut text).unwrap();
        out.push((part.name().unwrap().into_owned(), text));
    }
    out
}

fn part<'a>(parts: &'a [(String, String)], name: &str) -> &'a str {
    &parts.iter().find(|(one, _)| one == name).unwrap_or_else(|| panic!("no {name}")).1
}

/// How many formulas stand in the table named `name`.
fn formulas_in(export: &Export, name: &str) -> usize {
    let find = |sheet: &sheet_export::Sheet| {
        let table = sheet.tables.iter().find(|table| table.name == name)?;
        let cells = sheet.cells.iter().filter(|(at, _)| table.range.contains(**at));
        Some(cells.filter(|(_, cell)| cell.formula.is_some()).count())
    };
    export.book.sheets.iter().find_map(find).unwrap_or_else(|| panic!("no table {name}"))
}

#[test]
fn every_other_pivot_has_formulas() {
    // Beside pivots that are PivotTables, and in a workbook without one.
    let export = folder::live(&fixture());
    assert!(formulas_in(&export, "ByMonth") > 0);
    let export = folder::live(&folder::pivots());
    for name in ["ByRegion", "ByQuarter", "Busy"] {
        assert!(!is_native(&export, name));
        assert!(formulas_in(&export, name) > 0, "{name}");
    }
}

#[test]
fn a_pivot_that_excel_can_hold_is_a_pivot_table() {
    let export = folder::live(&fixture());
    let mut names: Vec<_> = natives(&export).iter().map(|pivot| pivot.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["Across", "All", "Best", "ByBoat", "ByDay", "ByRegion"]);
    // Excel has no months of one year each.
    assert!(!is_native(&export, "ByMonth"));

    let all = parts(&write_xlsx(&export.book).unwrap());
    let count = |start: &str| all.iter().filter(|(name, _)| name.starts_with(start)).count();
    assert_eq!(count("xl/pivotTables/pivotTable"), 6);
    assert_eq!(count("xl/pivotCache/pivotCacheDefinition"), 6);
    assert_eq!(count("xl/pivotCache/pivotCacheRecords"), 6);
    assert_eq!(part(&all, "xl/workbook.xml").matches("<pivotCache ").count(), 6);
    assert_eq!(part(&all, "[Content_Types].xml").matches("pivotCacheRecords+xml").count(), 6);
    let links = part(&all, "xl/worksheets/_rels/sheet2.xml.rels");
    assert!(links.contains("../pivotTables/pivotTable1.xml"), "{links}");
}

#[test]
fn a_pivot_table_reads_its_table_and_keeps_our_words() {
    let export = folder::live(&fixture());
    let all = parts(&write_xlsx(&export.book).unwrap());
    let cache = part(&all, "xl/pivotCache/pivotCacheDefinition1.xml");
    assert!(cache.contains("<worksheetSource name=\"Trips\"/>") && cache.contains("refreshOnLoad"));
    // Two spellings that differ in capitals are one item.
    assert!(cache.contains("<sharedItems containsBlank=\"1\" count=\"4\">"), "{cache}");
    let table = part(&all, "xl/pivotTables/pivotTable1.xml");
    // Excel refuses a value that is called what a column is called.
    assert!(table.contains("<dataField name=\"Revenue \" fld=\"4\""), "{table}");
    assert!(table.contains("grandTotalCaption=\"Total\"") && table.contains("ref=\"B4:C9\""));
    let boats = part(&all, "xl/pivotTables/pivotTable2.xml");
    assert!(boats.contains("name=\"Where\"") && boats.contains("fillDownLabels=\"1\""));
    assert!(
        boats.contains("showDataAs=\"percentOfTotal\"") && boats.contains("subtotal=\"count\"")
    );
    let best = parts(&write_xlsx(&export.book).unwrap());
    let best = part(&best, "xl/pivotTables/pivotTable4.xml");
    assert!(best.contains("sortType=\"descending\"") && best.contains("<x v=\"1\"/></reference>"));
    assert!(best.contains("rowGrandTotals=\"0\" colGrandTotals=\"0\""), "{best}");
}

#[test]
fn column_groups_take_the_row_above() {
    let export = folder::live(&fixture());
    let sheet = export.book.sheets.iter().find(|sheet| sheet.name == "Across sheet").unwrap();
    let text = |at: &str| sheet.cells[&at.parse().unwrap()].value.clone();
    assert_eq!(text("B3"), CellValue::Text("Revenue".into()));
    assert_eq!(text("C3"), CellValue::Text("Boat".into()));
    assert_eq!(sheet.pivots[0].excel_range().to_string(), "B3:E9");

    let taken = changed(&[("sheets/across.cells", "A1 ", "C3   \"Boats\"\nA1 ")]);
    assert!(!is_native(&taken, "Across") && is_native(&taken, "ByRegion"));
    let top = changed(&[("pivots/across.json", "!B4", "!B1")]);
    assert!(!is_native(&top, "Across"));
}

#[test]
fn a_pivot_that_something_reads_stays_a_table() {
    for formula in [
        "=SUM(ByRegion[Revenue])",
        "='ByRegion sheet'!C5*2",
        "=SUM('ByRegion sheet'!C:C)",
        "=SUM(INDIRECT(\"B1:B2\"))",
    ] {
        let line = format!("H1   {formula}\nA1 ");
        let export = changed(&[("sheets/all.cells", "A1 ", &line)]);
        assert!(!is_native(&export, "ByRegion"), "{formula}");
        write_xlsx(&export.book).unwrap();
    }
    let named = changed(&[(
        "workbook.json",
        "\"sheets\"",
        "\"names\": [{\"name\": \"Best2\", \"ref\": \"'ByRegion sheet'!$C$5\"}], \"sheets\"",
    )]);
    assert!(!is_native(&named, "ByRegion") && is_native(&named, "ByBoat"));
}

#[test]
fn formulas_of_another_pivot_are_no_readers() {
    // The one by month filters on a text that is the name of the other.
    let export = changed(&[
        ("pivots/by-boat.json", "\"ByBoat\"", "\"Islands\""),
        (
            "pivots/by-month.json",
            "\"totals\"",
            "\"filters\": [{\"column\": \"Region\", \"op\": \"equal\", \"value\": \"Islands\"}], \"totals\"",
        ),
    ]);
    assert!(formulas_in(&export, "ByMonth") > 0);
    assert!(is_native(&export, "Islands"));
}

#[test]
fn a_table_with_the_name_of_a_pivot_stays() {
    let mut files = fixture();
    let own = r#"{"version": 1, "name": "ByRegion", "ref": "'ByRegion sheet'!H1:H2", "columns": ["Mine"]}"#;
    files.insert("tables/mine.json".into(), own.into());
    let cells = files.get_mut("sheets/by-region.cells").unwrap();
    cells.push_str("H1   \"Mine\"\nH2   5\n");
    let export = folder::live(&files);
    let tables = export.book.sheets.iter().flat_map(|sheet| &sheet.tables);
    let kept: Vec<_> = tables.filter(|table| table.name == "ByRegion").collect();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].range.to_string(), "H1:H2");
    assert!(natives(&export).iter().all(|pivot| pivot.name != "ByRegion"));
}

#[test]
fn a_pivot_over_one_of_two_sources_with_a_name_is_no_pivot_table() {
    let mut files = fixture();
    let data = r#"{"version": 1, "name": "Trips", "source": {"format": "csv", "path": "examples/data/bike-rides.csv"},
        "columns": [{"name": "Region", "type": "text"}, {"name": "Revenue", "type": "number"}]}"#;
    files.insert("data/trips.json".into(), data.into());
    assert!(!natives(&folder::live(&files)).iter().any(|pivot| pivot.source == "Trips"));
}

#[test]
fn a_pivot_that_a_chart_shows_stays_a_table() {
    let mut files = fixture();
    let chart = r#"{"version": 1, "type": "bar", "categories": "ByRegion[Region]",
        "series": [{"values": "ByRegion[Revenue]"}], "title": "Regions",
        "place": {"sheet": "all", "cell": "F2", "width": 480, "height": 280}}"#;
    files.insert("charts/regions.json".into(), chart.into());
    let export = folder::live(&files);
    assert_eq!(export.book.sheets.iter().map(|sheet| sheet.charts.len()).sum::<usize>(), 1);
    assert!(!is_native(&export, "ByRegion") && is_native(&export, "ByBoat"));
}

#[test]
fn two_pivots_with_one_name_are_one_pivot_table() {
    let mut files = fixture();
    let again = files["pivots/by-region.json"].replace("'ByRegion sheet'!B4", "'All sheet'!H20");
    files.insert("pivots/region-again.json".into(), again);
    let export = folder::live(&files);
    assert_eq!(natives(&export).iter().filter(|pivot| pivot.name == "ByRegion").count(), 1);
    let told = |note: &&String| note.contains("H20") && note.contains("is a PivotTable");
    assert_eq!(export.notes.iter().filter(told).count(), 0, "{:?}", export.notes);
    write_xlsx(&export.book).unwrap();
}

#[test]
fn a_group_without_a_value_shows_zero() {
    let export = folder::live(&fixture());
    let all = parts(&write_xlsx(&export.book).unwrap());
    let count =
        |n: u8| part(&all, &format!("xl/pivotTables/pivotTable{n}.xml")).contains("missingCaption");
    // The averages by day are the only ones where nothing is not zero.
    assert_eq!((1..=6).filter(|n| !count(*n)).count(), 1);
}

#[test]
fn a_pivot_that_excel_would_work_out_in_another_way_stays_a_table() {
    let by_region = "pivots/by-region.json";
    for (path, from, to) in [
        (by_region, "\"sum\"", "\"distinct\""),
        (by_region, "\"totals\"", "\"top\": 2, \"totals\""),
        (
            by_region,
            "\"totals\"",
            "\"filters\": [{\"column\": \"Trips\", \"op\": \"greater\", \"value\": 2}], \"totals\"",
        ),
        // A header that another column has as its name.
        (by_region, "\"Region\"", "\"Region\", \"label\": \"Boat\""),
        // Texts beside numbers, a text without letters, and an error.
        ("sheets/trips.cells", "C5   \"", "C5   7\nK5   \""),
        ("sheets/trips.cells", "C5   \"", "C5   =\"\"\nK5   \""),
        ("sheets/trips.cells", "C5   \"", "C5   =1/0\nK5   \""),
        // Numbers that are others tomorrow.
        ("sheets/trips.cells", "D5   ", "D5   =DAY(TODAY())\nK5   "),
    ] {
        let export = changed(&[(path, from, to)]);
        let name = if path == by_region { "ByRegion" } else { "ByBoat" };
        assert!(!is_native(&export, name), "{to}");
        write_xlsx(&export.book).unwrap();
    }
}

#[test]
fn cells_that_do_not_show_what_the_source_holds_are_refused() {
    let mut export = folder::live(&fixture());
    let on = export.book.sheets.iter().position(|sheet| !sheet.pivots.is_empty()).unwrap();
    let pivot = export.book.sheets[on].pivots[0].clone();
    assert_eq!(check_pivot(&export.book, on, &pivot), None);
    let first = "B5".parse().unwrap();
    export.book.sheets[on].cells.get_mut(&first).unwrap().value = CellValue::Text("Bay".into());
    assert!(check_pivot(&export.book, on, &pivot).unwrap().contains("do not show the groups"));
    let error = write_xlsx(&export.book).unwrap_err().to_string();
    assert!(error.starts_with("The PivotTable ByRegion cannot be written"), "{error}");
}
