//! Reading real files: every kind, the way the types come out, and what happens when a file is not
//! what it was said to be.

use std::path::Path;

use sheet_data::{Answer, Datum, Got, Grid, Known, Query, Reads, plan};
use sheet_model::files::{DataColumn, DataSource, DataType, Pivot, SourceFile};
use sheet_model::{CellValue, ErrorCode};
use sheet_source::{Found, answer, discover, format_of, scan};

fn source(path: &str) -> SourceFile {
    SourceFile {
        path: path.into(),
        format: format_of(path).unwrap(),
        delimiter: None,
        decimal: None,
        skip: None,
        sheet: None,
        other: Default::default(),
    }
}

/// How a file is read once its proposed types are taken as they are.
fn reads(found: &Found) -> Reads {
    let column = |(name, column): &(String, sheet_data::Column)| DataColumn {
        name: name.clone(),
        from: None,
        kind: column.kind,
        order: column.order,
        format: column.format.map(str::to_string),
        other: Default::default(),
    };
    Reads {
        source: found.source.clone(),
        columns: found.columns.iter().map(column).collect(),
        empty: Vec::new(),
    }
}

fn first(root: &Path, from: Reads, most: u32) -> Answer {
    answer(root, &Query::Rows { from, most })
}

fn grid(answer: Answer) -> Grid {
    match answer.got {
        Got::Grid(grid) => grid,
        Got::Problem { why, .. } => panic!("{why}"),
    }
}

fn why(answer: Answer) -> (ErrorCode, String) {
    match answer.got {
        Got::Grid(grid) => panic!("{grid:?}"),
        Got::Problem { error, why } => (error, why),
    }
}

fn kinds(found: &Found) -> Vec<(&str, DataType)> {
    found.columns.iter().map(|(name, column)| (name.as_str(), column.kind)).collect()
}

fn text(text: &str) -> CellValue {
    CellValue::Text(text.into())
}

struct Project(tempfile::TempDir);

impl Project {
    fn with(path: &str, content: impl AsRef<[u8]>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(path), content).unwrap();
        Self(dir)
    }

    fn root(&self) -> &Path {
        self.0.path()
    }

    fn found(&self, path: &str) -> Found {
        discover(self.root(), &source(path), &[]).unwrap()
    }
}

use CellValue::Number as N;

#[test]
fn a_csv_file_with_everything_that_exports_put_in_one() {
    let csv = "\u{feff}Station,Rides, Day ,Rides\r\n\"Harbour, east\",\"1,200.5\",2027-01-05,1\r\n\
               \"The \"\"Hub\"\"\n(north)\",7,2027-02-28,\r\n";
    let project = Project::with("rides.csv", csv);
    let found = project.found("rides.csv");
    use DataType::{Date, Number, Text};
    assert_eq!(
        kinds(&found),
        [("Station", Text), ("Rides", Number), ("Day", Date), ("Rides 2", Number)]
    );
    assert_eq!(found.rows, 2);
    let grid = grid(first(project.root(), reads(&found), 1));
    assert_eq!(grid.rows, [[text("Harbour, east"), N(1200.5), N(46_392.0), N(1.0)]]);
    assert_eq!(grid.cut_from, Some(2));
}

#[test]
fn delimiters_and_encodings_are_found_out() {
    let project = Project::with("a.csv", "Ort;Fahrten\nZürich;1,5\n");
    assert_eq!(project.found("a.csv").source.delimiter, Some(';'));
    let mut comma = source("a.csv");
    comma.decimal = Some(',');
    let found = discover(project.root(), &comma, &[]).unwrap();
    assert_eq!(grid(first(project.root(), reads(&found), 9)).rows[0], [text("Zürich"), N(1.5)]);

    let project = Project::with("a.csv", b"Ort,N\nZ\xfcrich,1\n");
    let found = project.found("a.csv");
    assert!(found.notes[0].contains("Windows-1252"), "{:?}", found.notes);
    assert_eq!(grid(first(project.root(), reads(&found), 9)).rows[0][0], text("Zürich"));

    let wide: Vec<u8> =
        "\u{feff}Ort\tN\nZürich\t1\n".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let project = Project::with("a.tsv", wide);
    let found = project.found("a.tsv");
    assert_eq!(grid(first(project.root(), reads(&found), 9)).rows[0], [text("Zürich"), N(1.0)]);
}

#[test]
fn the_delimiter_is_the_one_that_fits_the_rows() {
    let sniffed = |csv: &str| Project::with("a.csv", csv).found("a.csv").source.delimiter;
    assert_eq!(sniffed("Station;Rides, total;Day\nA;1,5;x\nB;2,5;y\n"), Some(';'));
    assert_eq!(sniffed("Name, first|Rides\nA|1\n"), Some('|'));
    assert_eq!(sniffed("Name;Rides,Day,Note\nA,1,x\n"), None);
}

#[test]
fn a_quote_that_is_never_closed_stops_the_file() {
    let project = Project::with("a.csv", "Day,Note\n1,a\n2,\"b\n3,c\n4,d\n");
    let error = discover(project.root(), &source("a.csv"), &[]).unwrap_err();
    assert!(error.why.contains("the quote that opens in line 3 is never closed"), "{}", error.why);
    let why = |csv: &str| {
        let project = Project::with("a.csv", csv);
        discover(project.root(), &source("a.csv"), &[]).unwrap_err().why
    };
    assert!(why("a;b\n1;\"x\n").contains("line 2 is never closed"));
    assert!(why("\nName\nSmith, John\n").contains("line 3 of a.csv has 2 values"));
    let old = Project::with("a.csv", "Name,N\r\"Smith,\",1\r\"Jones\",2\r").found("a.csv");
    assert_eq!(old.rows, 2);
    // One in the middle of a value, and one with quotes and lines inside, are fine.
    let csv = "Size,Note\r\n5\" pipe,\"say \"\"x\"\",\r\n\r\nand more\"\r\n7,\"\"\r\n";
    let found = Project::with("a.csv", csv).found("a.csv");
    assert_eq!((found.rows, found.columns[1].1.blanks), (2, 1));
}

#[test]
fn an_empty_line_is_a_row_when_there_is_one_column() {
    let project = Project::with("a.csv", "\nRating\n5\n\n4\n\n3\n\n\n");
    let found = project.found("a.csv");
    assert_eq!((found.rows, found.columns[0].1.blanks), (5, 2));
    let rows = grid(first(project.root(), reads(&found), 9)).rows;
    assert_eq!(rows.concat(), [N(5.0), CellValue::Blank, N(4.0), CellValue::Blank, N(3.0)]);
    let found = Project::with("a.csv", "A,B\n1,2\n\n3,4\n").found("a.csv");
    assert_eq!(found.rows, 2);
}

#[test]
fn a_row_of_the_wrong_length_stops_the_file() {
    let project = Project::with("a.csv", "Title\n\nA,B\n1,2\n3\n");
    let mut skipping = source("a.csv");
    skipping.skip = Some(2);
    let error = discover(project.root(), &skipping, &[]).unwrap_err();
    assert!(error.why.contains("line 5 of a.csv has 1 values"), "{}", error.why);
    // Empty values past the header are only commas too many.
    let project = Project::with("a.csv", "A,B\n1,2,,\n");
    assert_eq!(project.found("a.csv").rows, 1);
}

#[test]
fn a_file_that_changed_says_what_no_longer_fits() {
    let project = Project::with("a.csv", "A,B\n1,2\n");
    let from = reads(&project.found("a.csv"));
    std::fs::write(project.root().join("a.csv"), "A,B\n1,2\n3,many\n4,lots\n").unwrap();
    let after = first(project.root(), from.clone(), 9);
    assert_eq!(after.notes, ["B: `many` in row 2 is not a number, and 1 more"]);
    assert_eq!(grid(after).rows[1], [N(3.0), CellValue::error(ErrorCode::Value)]);

    std::fs::write(project.root().join("a.csv"), "A,C\n1,2\n").unwrap();
    let (error, message) = why(first(project.root(), from.clone(), 9));
    assert_eq!(error, ErrorCode::Ref);
    assert!(message.contains("no column `B` any more; its columns are A, C"), "{message}");

    std::fs::remove_file(project.root().join("a.csv")).unwrap();
    let (error, message) = why(first(project.root(), from, 9));
    assert_eq!((error, message.as_str()), (ErrorCode::Connect, "there is no file at a.csv"));
}

#[test]
fn nothing_outside_the_project_is_read() {
    let outside = Project::with("secret.csv", "A\n1\n");
    let project = Project::with("a.csv", "A\n1\n");
    // Windows makes links only for developers.
    #[cfg(unix)]
    {
        let link = project.root().join("link.csv");
        std::os::unix::fs::symlink(outside.root().join("secret.csv"), link).unwrap();
        let error = discover(project.root(), &source("link.csv"), &[]).unwrap_err();
        assert!(error.why.contains("the project"), "{}", error.why);
    }
    let absolute = outside.root().join("secret.csv").display().to_string();
    for path in ["../secret.csv", &absolute, "a/../../x.csv"] {
        let error = discover(project.root(), &source(path), &[]).unwrap_err();
        assert!(error.why.contains("the project"), "{path}: {}", error.why);
    }
}

#[test]
fn parquet_keeps_its_types_in_every_compression() {
    let root = Path::new("tests/files");
    for codec in ["none", "snappy", "gzip", "brotli", "lz4", "zstd"] {
        let found = discover(root, &source(&format!("types-{codec}.parquet")), &[]).unwrap();
        use DataType::{Boolean, Date, Number, Text};
        assert_eq!(
            kinds(&found),
            [
                ("Station", Text),
                ("Rides", Number),
                ("Small", Number),
                ("Share", Number),
                ("Cost", Number),
                ("Wide", Number),
                ("Day", Date),
                ("At", Date),
                ("Clock", Number),
                ("Open", Boolean),
                ("Code", Text),
                ("Kind", Text),
            ],
            "{codec}"
        );
        assert!(found.notes[0].contains("Tags"));
        let rows = grid(first(root, reads(&found), 9)).rows;
        // 09:30:15 on the day, without the parts of a second.
        let at = "2027-01-05T09:30:15".parse::<sheet_model::Date>().unwrap().serial();
        assert_eq!(
            rows[0],
            [
                text("Harbour"),
                N(10.0),
                N(200.0),
                N(0.1),
                N(0.1),
                N(0.1),
                N(46_392.0),
                N(at),
                N(0.5),
                CellValue::Bool(true),
                text("9007199254740993"),
                text("a"),
            ],
            "{codec}"
        );
        assert_eq!(
            (&rows[1][0], &rows[1][4], &rows[1][5]),
            (&text("Zürich"), &N(-1234.56), &N(-1234.56))
        );
        assert_eq!(rows[1][1], CellValue::Blank);
        assert_eq!(rows[2][3..6], vec![CellValue::Blank; 3]);
        assert_eq!(rows[2][11], text("a"));
    }
}

#[test]
fn a_file_that_is_not_parquet_or_excel_says_so() {
    let project = Project::with("a.parquet", "A,B\n1,2\n");
    std::fs::write(project.root().join("a.xlsx"), "A,B\n1,2\n").unwrap();
    let error = |path| discover(project.root(), &source(path), &[]).unwrap_err().why;
    assert!(error("a.parquet").contains("cannot be read as Parquet"));
    assert!(error("a.xlsx").contains("cannot be read as an Excel workbook"));
}

#[test]
fn long_whole_numbers_past_the_first_rows_are_noticed() {
    let project = tempfile::tempdir().unwrap();
    std::fs::copy("tests/files/late-long.parquet", project.path().join("a.parquet")).unwrap();
    let found = discover(project.path(), &source("a.parquet"), &[]).unwrap();
    let column = &found.columns[0].1;
    assert_eq!(column.kind, DataType::Text);
    assert!(column.doubt.as_ref().unwrap().contains("9007199254740993"), "{column:?}");
    let mut from = reads(&found);
    from.columns[0].kind = DataType::Number;
    assert_eq!(found.columns[1].1.kind, DataType::Text);
    let answer = first(project.path(), from.clone(), 1);
    assert!(answer.notes[0].contains("too long to be kept exactly"), "{:?}", answer.notes);
    // Ids stored as decimals keep every digit as text.
    let ids: Vec<CellValue> =
        grid(first(project.path(), reads(&found), 2)).rows.iter().map(|r| r[1].clone()).collect();
    assert_eq!(ids, [text("12345678901234567890"), text("12345678901234567891")]);
    let rows = sheet_source::count(project.path(), &from).unwrap();
    assert_eq!(rows, 100_002);
}

/// The file counts its days from 1904, and the program that wrote it left the formulas' results out.
#[test]
fn excel_times_and_formulas_without_results() {
    let project = tempfile::tempdir().unwrap();
    std::fs::copy("tests/files/days-from-1904.xlsx", project.path().join("a.xlsx")).unwrap();
    let found = discover(project.path(), &source("a.xlsx"), &[]).unwrap();
    use DataType::{Date, Number, Text};
    assert_eq!(kinds(&found), [("Day", Date), ("Start", Number), ("Double", Text)]);
    assert!(found.notes[0].starts_with("2 formulas have no result"), "{:?}", found.notes);
    let answer = first(project.path(), reads(&found), 9);
    assert!(answer.notes[0].contains("Double: the formula in row 1 has no result"));
    let missing = CellValue::error(ErrorCode::GettingData);
    let rows = grid(answer).rows;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0], [N(46_392.0), N(0.375), missing]);
}

#[test]
fn an_excel_sheet_is_read_from_its_header_down() {
    use rust_xlsxwriter::{ExcelDateTime, Format, Formula, Workbook};
    let mut book = Workbook::new();
    book.add_worksheet().set_name("Notes").unwrap().write(0, 0, "Nothing here").unwrap();
    let sheet = book.add_worksheet().set_name("Rides").unwrap();
    let day = Format::new().set_num_format("yyyy-mm-dd");
    for (col, name) in (1..).zip(["Station", "Day", "Rides", "Open"]) {
        sheet.write(2, col, name).unwrap();
    }
    sheet.write(3, 1, "Harbour").unwrap();
    sheet.write_with_format(3, 2, ExcelDateTime::from_ymd(2027, 1, 5).unwrap(), &day).unwrap();
    sheet.write_formula(3, 3, Formula::new("=5+5").set_result("10")).unwrap();
    sheet.write(3, 4, true).unwrap();
    sheet.write(5, 1, "Museum").unwrap();
    sheet.write(5, 9, "a note beside the table").unwrap();
    let project = Project::with("a.xlsx", book.save_to_buffer().unwrap());

    let mut asked = source("a.xlsx");
    asked.sheet = Some("rides".into());
    let found = discover(project.root(), &asked, &[]).unwrap();
    use DataType::{Boolean, Date, Number, Text};
    assert_eq!(
        kinds(&found),
        [("Station", Text), ("Day", Date), ("Rides", Number), ("Open", Boolean)]
    );
    assert!(found.notes[0].contains("1 values, the first in J6"), "{:?}", found.notes);
    let rows = grid(first(project.root(), reads(&found), 9)).rows;
    assert_eq!(rows[0], [text("Harbour"), N(46_392.0), N(10.0), CellValue::Bool(true)]);
    assert_eq!(rows.len(), 2);
    assert_eq!(project.found("a.xlsx").source.sheet.as_deref(), Some("Notes"));
    asked.sheet = Some("Plan".into());
    let error = discover(project.root(), &asked, &[]).unwrap_err();
    assert!(error.why.contains("no sheet `Plan`; its sheets are Notes, Rides"), "{}", error.why);
}

#[test]
fn reading_stops_when_it_is_told_to() {
    let project = Project::with("a.csv", "A,B\n1,2\n3,4\nbroken\n");
    std::fs::write(project.root().join("b.csv"), "A,B\n1,2\n").unwrap();
    let from = reads(&project.found("b.csv"));
    let from = Reads { source: source("a.csv"), ..from };
    let mut seen = Vec::new();
    scan(project.root(), &from, &["B".into()], &mut |row| {
        seen.push(matches!(row, [Datum::Number(_)]));
        seen.len() < 2
    })
    .unwrap();
    assert_eq!(seen, [true, true]);
}

/// The figures were added up by another program.
#[test]
fn the_examples_pivot_comes_out_right() {
    let project = Path::new("../..");
    let read = |file: &str| {
        std::fs::read_to_string(project.join("examples/bike-share.sheet").join(file)).unwrap()
    };
    let data: DataSource = serde_json::from_str(&read("data/rides.json")).unwrap();
    let pivot: Pivot = serde_json::from_str(&read("pivots/rides-by-month.json")).unwrap();
    let plan = plan(&pivot, &Known::all(&data), &|at| panic!("it reads no cell, and not {at}"));
    let answer = answer(project, &Query::Pivot { from: Reads::from(&data), plan: plan.unwrap() });
    assert!(answer.notes.is_empty(), "{:?}", answer.notes);
    let Got::Grid(grid) = answer.got else { panic!("{:?}", answer.got) };
    assert_eq!(grid.columns, ["Month", "Casual", "Member", "Total"]);
    let formats: Vec<_> = grid.formats.iter().map(|f| f.as_deref().unwrap()).collect();
    assert_eq!(formats, ["month", "integer", "integer", "integer"]);
    assert_eq!(grid.rows.len(), 7);
    let march = "2026-03-01".parse::<sheet_model::Date>().unwrap().serial();
    assert_eq!(grid.rows[2], [march, 837.0, 1986.0, 2823.0].map(CellValue::Number));
    let total = [5348.0, 12344.0, 17692.0].map(CellValue::Number);
    assert_eq!(grid.rows[6][0], CellValue::Text("Total".into()));
    assert_eq!(grid.rows[6][1..], total);
}
