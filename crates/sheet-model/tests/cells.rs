//! Sheet files read and write back without loss.

use sheet_model::cells::{CellLine, Content, MAX_FILL, SheetCells};
use sheet_model::style::Role;
use sheet_model::{CellPos, ErrorCode};

fn pos(a1: &str) -> CellPos {
    a1.parse().unwrap()
}

/// Reads a file that must have no problems.
fn clean(text: &str) -> SheetCells {
    let (sheet, problems) = SheetCells::read(text);
    assert!(problems.is_empty(), "{problems:?}");
    sheet
}

/// A sheet with the given cell lines.
fn with(lines: &str) -> String {
    format!("# sheet: Plan\n# rows: r1..r9\n# cols: c1..c9\n{lines}")
}

/// The one problem in a sheet with these lines.
fn problem(lines: &str) -> String {
    let (sheet, problems) = SheetCells::read(&with(lines));
    assert_eq!(problems.len(), 1, "{lines}: {problems:?}");
    assert_eq!(sheet.write(Some(&with(lines))), with(lines), "kept as written");
    problems[0].to_string()
}

#[test]
fn the_examples_are_written_the_way_the_writer_writes() {
    let mut seen = 0;
    for book in std::fs::read_dir("../../examples").unwrap() {
        let Ok(files) = std::fs::read_dir(book.unwrap().path().join("sheets")) else { continue };
        for file in files.map(|f| f.unwrap().path()) {
            if file.extension().is_some_and(|e| e == "cells") {
                let text = std::fs::read_to_string(&file).unwrap();
                assert_eq!(clean(&text).write(None), text, "{file:?}");
                seen += 1;
            }
        }
    }
    assert!(seen >= 4);
}

#[test]
fn every_kind_of_content_round_trips() {
    let contents = [
        Content::Blank,
        Content::Number(-2.5),
        Content::Number(0.1 + 0.2),
        Content::Number(1e300),
        Content::Number(5e-324),
        Content::Number(9_007_199_254_740_993.0),
        Content::Text("".into()),
        Content::Text("two  spaces  @input \"quoted\" \\ \n\t é 🚲".into()),
        Content::Text("=not a formula".into()),
        Content::Bool(false),
        Content::Date("2027-01-31".parse().unwrap()),
        Content::Date("2027-01-31T09:30:00".parse().unwrap()),
        Content::Error(ErrorCode::NotAvailable),
        Content::Formula("=B4*(1+Growth)".into()),
        Content::Formula("=A1 +  @total".into()),
        Content::Formula("=A1  fmt:x".into()),
        Content::Formula("=IF(A1,\"a  @calc\",'My  @calc'!B2)+T[a  @calc]".into()),
        Content::Formula("=A1&\"\n\"".into()),
        Content::Formula("=A1 ".into()),
        Content::Formula("=\"never closed".into()),
        Content::Formula("=T[never closed".into()),
        Content::Formula("=@A:A".into()),
    ];
    for content in contents {
        for role in [None, Some(Role::Calc)] {
            let mut sheet = SheetCells::new("Plan");
            let cell = CellLine { role, ..CellLine::new(content.clone()) };
            sheet.cells.insert(pos("B2"), cell.clone());
            let text = sheet.write(None);
            assert_eq!(text.lines().count(), 4, "{text}");
            assert_eq!(clean(&text).cells[&pos("B2")], cell, "{text}");
        }
    }
}

#[test]
fn attributes_start_at_two_spaces() {
    let sheet = clean(&with(
        "A1 =B4 * 2  @calc fmt:integer style:big\nA2 =B4 @total\nA3\t400 @input\nA4 =A1  +  A2\n",
    ));
    let a1 = &sheet.cells[&pos("A1")];
    assert_eq!(a1.content, Content::Formula("=B4 * 2".into()));
    assert_eq!((a1.role, a1.format.as_deref()), (Some(Role::Calc), Some("integer")));
    assert_eq!(a1.style.as_deref(), Some("big"));
    assert_eq!(sheet.cells[&pos("A2")].content, Content::Formula("=B4 @total".into()));
    assert_eq!(sheet.cells[&pos("A3")].role, Some(Role::Input));
    assert_eq!(sheet.cells[&pos("A4")].content, Content::Formula("=A1  +  A2".into()));
}

#[test]
fn an_edit_changes_only_its_own_line() {
    let text = "\
# sheet:Plan
# A note about the plan
A1 \"Bikes\"   @label
A2    400.0 @input

# Growth, agreed in May
A3   =A2*1.1  @calc fill:A3:C3
B2   1e2
";
    let mut sheet = clean(text);
    assert_eq!(sheet.name, "Plan");
    sheet.cells.get_mut(&pos("A2")).unwrap().content = Content::Number(425.0);
    let expected = "\
# sheet:Plan
# rows: r1..r3
# cols: c1..c3
# A note about the plan
A1 \"Bikes\"   @label
A2   425  @input
B2   1e2

# Growth, agreed in May
A3   =A2*1.1  @calc fill:A3:C3
";
    assert_eq!(sheet.write(Some(text)), expected);

    // Without the cell below them, notes stay in their place.
    sheet.cells.remove(&pos("A3"));
    sheet.cells.insert(pos("A9"), CellLine::new(Content::Bool(true)));
    let after = sheet.write(Some(expected));
    assert!(after.ends_with("B2   1e2\n\n# Growth, agreed in May\nA9   TRUE\n"), "{after}");
    assert!(after.contains("# rows: r1..r9\n"));
}

#[test]
fn ids_written_by_hand_are_kept_until_they_change() {
    let text = "# sheet: Plan\n# rows: r1 r2 r3\n# cols: c1\nA3 1\n";
    let mut sheet = clean(text);
    assert_eq!(sheet.write(Some(text)), text);
    sheet.cells.insert(pos("B1"), CellLine::new(Content::Number(2.0)));
    let after = sheet.write(Some(text));
    assert_eq!(after, "# sheet: Plan\n# rows: r1 r2 r3\n# cols: c1..c2\nB1   2\nA3 1\n");
}

#[test]
fn fill_runs_spread_and_own_lines_win() {
    let sheet = clean(&with(
        "B2   =A2+$A$1  @calc fill:B2:D3\nC2   blank\nD3   7  @input\nB5   \"-\"  fill:B5:C5\n",
    ));
    let cells = sheet.expand();
    let shown: Vec<(String, Content, Option<Role>)> =
        cells.into_iter().map(|(p, c)| (p.to_string(), c.content, c.role)).collect();
    let formula = |f: &str| Content::Formula(f.into());
    let calc = Some(Role::Calc);
    let dash = Content::Text("-".into());
    let expected = [
        ("B2", formula("=A2+$A$1"), calc),
        ("C2", Content::Blank, None),
        ("D2", formula("=C2+$A$1"), calc),
        ("B3", formula("=A3+$A$1"), calc),
        ("C3", formula("=B3+$A$1"), calc),
        ("D3", Content::Number(7.0), Some(Role::Input)),
        ("B5", dash.clone(), None),
        ("C5", dash, None),
    ];
    assert_eq!(shown, expected.map(|(p, c, r)| (p.to_string(), c, r)));
}

#[test]
fn a_run_moves_with_its_cell() {
    let mut sheet = clean(&with("A2   =C2  fill:A2:A4\n"));
    let run = sheet.cells.remove(&pos("A2")).unwrap();
    sheet.cells.insert(pos("B5"), run.clone());
    assert_eq!(sheet.expand().len(), 3);
    assert!(sheet.write(None).ends_with("B5   =C2  fill:B5:B7\n"));
    sheet.cells = [(pos("B1048575"), run)].into();
    assert!(sheet.write(None).ends_with(" fill:B1048575:B1048576\n"));
}

#[test]
fn a_run_never_guesses_for_a_line_that_does_not_read() {
    let (sheet, _) = SheetCells::read(&with("B2   =A2*2  fill:B2:D2\nC2   1,000  @input\n"));
    let cells = sheet.expand();
    assert_eq!(cells[&pos("C2")].content, Content::Error(ErrorCode::Unreadable));
    assert_eq!(cells[&pos("D2")].content, Content::Formula("=C2*2".into()));
    for line in [" C2   1000", "c2   1000", "$C$2 1000", "c2 TRUE", "C2\u{a0}1000", "C2"] {
        let (sheet, _) = SheetCells::read(&with(&format!("B2   =A2*2  fill:B2:D2\n{line}\n")));
        assert_eq!(sheet.expand()[&pos("C2")].content, Content::Error(ErrorCode::Unreadable));
    }
}

#[test]
fn a_line_that_does_not_read_is_set_aside_once_its_cell_changes() {
    let text = "# sheet: A\nA1   1\nC20   1,000\n";
    let (mut sheet, _) = SheetCells::read(text);
    assert_eq!((sheet.rows.len(), sheet.cols.len()), (20, 3));
    sheet.set(pos("C20"), Some(CellLine::new(Content::Number(1000.0))));
    let saved = sheet.write(Some(text));
    assert!(saved.ends_with("A1   1\nC20  1000\n# duplicate: C20   1,000\n"), "{saved}");
    sheet.set(pos("C20"), None);
    assert_eq!(sheet.expand().len(), 1);
}

#[test]
fn a_sentence_is_not_a_cell_far_away() {
    for line in ["top10 customers by revenue", "TOP10 customers by revenue"] {
        let (sheet, problems) = SheetCells::read(&format!("# sheet: A\nA1   1\n{line}\n"));
        assert_eq!((problems.len(), sheet.cols.len(), sheet.expand().len()), (1, 1, 1));
    }
    for line in ["C20   $1,000  @input", "C20   Bikes  @label", "C20"] {
        let (sheet, _) = SheetCells::read(&format!("# sheet: A\nA1   1\n{line}\n"));
        assert_eq!(sheet.expand()[&pos("C20")].content, Content::Error(ErrorCode::Unreadable));
    }
}

#[test]
fn a_run_past_the_limit_hides_the_run_under_it() {
    let lines = "A1   1  fill:A1:B1000000\nB2   2  fill:B2:C3\n";
    let (mut sheet, _) = SheetCells::read(&with(lines));
    assert_eq!(sheet.unused_runs()[&pos("B2")], "B2:C3".parse().unwrap());
    let cells = sheet.expand();
    assert_eq!(cells[&pos("B3")].content, Content::Error(ErrorCode::Unreadable));
    assert_eq!(cells[&pos("B4")].content, Content::Number(1.0));
    // A later run still wins.
    let lines = "A1   1  fill:A1:C1000000\nB2   2  fill:B2:C3\n";
    let cells = SheetCells::read(&with(lines)).0.expand();
    assert_eq!(cells[&pos("C3")].content, Content::Number(2.0));
    // A run is as large as what fits on the sheet.
    let run = sheet.cells.remove(&pos("A1")).unwrap();
    sheet.set(pos("A1048576"), Some(run));
    assert_eq!((sheet.filled(), sheet.unused_runs().len()), (6, 0));
}

#[test]
fn runs_have_a_limit_together() {
    let lines = "A1   1  fill:A1:A1000000\nB1   1  fill:B1:B999998\nC1   1  fill:C1:C2\n";
    let (_, problems) = SheetCells::read(&with(lines));
    assert_eq!(problems, []);
    let text = with(&format!("{lines}D1   1  fill:D1:D3\n"));
    let (mut sheet, problems) = SheetCells::read(&text);
    assert_eq!(problems.len(), 1);
    assert!(problems[0].message.starts_with("the fill run at D1 is not used"), "{problems:?}");
    // It shows an error until there is room, before a save and after it.
    let error = Content::Error(ErrorCode::Unreadable);
    assert_eq!(sheet.expand()[&pos("D1")].content, error);
    assert_eq!(sheet.filled(), MAX_FILL + 3);
    sheet.set(pos("A1"), None);
    let saved = SheetCells::read(&sheet.write(Some(&text))).0;
    assert_eq!(saved, sheet);
    assert_eq!(saved.expand()[&pos("D3")].content, Content::Number(1.0));
}

#[test]
fn when_runs_overlap_the_later_one_wins() {
    let lines = "A1   1  fill:A1:C3\nB2   2  fill:B2:D2\n";
    assert_eq!(problem(lines), "line 5: the fill run at B2 overlaps the one at A1");
    let (sheet, _) = SheetCells::read(&with(lines));
    let cells = sheet.expand();
    assert_eq!(cells[&pos("C2")].content, Content::Number(2.0));
    assert_eq!(cells[&pos("C3")].content, Content::Number(1.0));
}

#[test]
fn what_cannot_be_read_is_reported_and_kept() {
    for (line, why) in [
        ("A1   Bikes  @label", "text goes in quotes"),
        ("A1   \"Bikes  @label", "no closing quote"),
        ("A1   \"a\\qb\"", "not valid text"),
        ("A1", "no content"),
        ("a1   4", "not a cell address"),
        ("A1   1,000", "not a value"),
        ("A1   .5", "not a value"),
        ("A1   inf", "not a value"),
        ("A1   1e999", "not a value"),
        ("A1   2027-02-30", "not a date"),
        ("A1   =", "a formula is"),
        ("A1   f\"B2\"", "a formula is"),
        ("A1   4 bikes", "not an attribute"),
        ("A1   \"x\"@label", "not an attribute"),
        ("<<<<<<< HEAD", "not a cell address"),
        // The cell itself still reads in these.
        ("A1   4  @inptu", "no role `@inptu`"),
        ("A1   4  @input @calc", "too many"),
        ("A1   4  array:A1:A3", "not a known attribute"),
        ("A1   4  fill:B1:B3", "must start at A1"),
        ("A1   4  fill:A1:XFD1048576", "not used"),
    ] {
        let message = problem(&format!("{line}\nB9   1\n"));
        assert!(message.starts_with("line 4: ") && message.contains(why), "{line}: {message}");
    }
    let (sheet, _) = SheetCells::read(&with("A1   4  @input array:A1:A3\n"));
    let mut a1 = sheet.cells[&pos("A1")].clone();
    assert_eq!((&a1.content, a1.role), (&Content::Number(4.0), Some(Role::Input)));
    a1.content = Content::Number(5.0);
    let mut edited = SheetCells::new("Plan");
    edited.cells.insert(pos("A1"), a1);
    assert!(edited.write(None).ends_with("A1   5  @input array:A1:A3\n"));
}

#[test]
fn a_second_line_for_a_cell_never_takes_the_place_of_the_first() {
    let text = with("B5   1\nA1   1\nB5   2\nA2   3\n");
    let (mut sheet, problems) = SheetCells::read(&text);
    assert_eq!(problems[0].to_string(), "line 6: B5 is already on line 4");
    sheet.cells.remove(&pos("B5"));
    let saved = sheet.write(Some(&text));
    assert_eq!(saved, with("A1   1\n# duplicate: B5   2\nA2   3\n"));
    let (again, problems) = SheetCells::read(&saved);
    assert_eq!(again.cells, sheet.cells);
    assert!(problems.len() == 1 && problems[0].message.contains("set aside"), "{problems:?}");
}

#[test]
fn an_attribute_that_was_refused_never_takes_effect_later() {
    let text = with("A1   4  @input @calc\nA2   5  fill:B1:B3\n");
    let (mut sheet, problems) = SheetCells::read(&text);
    assert_eq!(problems.len(), 2);
    sheet.cells.get_mut(&pos("A1")).unwrap().role = None;
    let moved = sheet.cells.remove(&pos("A2")).unwrap();
    sheet.cells.insert(pos("B1"), moved);
    assert_eq!(sheet.write(Some(&text)), with("A1   4\nB1   5\n"));
}

#[test]
fn ids_stay_with_their_rows_when_the_header_has_a_mistake() {
    let text = "# sheet: A\n# rows: r1..r4 r10 r5..r9 r10\n# cols: c1\nA9   1\n";
    let (sheet, problems) = SheetCells::read(text);
    assert_eq!(problems.len(), 1);
    assert_eq!((sheet.rows.position("r10"), sheet.rows.position("r5")), (Some(5), Some(6)));
    let saved = sheet.write(Some(text));
    assert!(saved.contains("# rows: r1..r4 r10 r5..r9 r11\n"), "{saved}");
    assert_eq!(clean(&saved).rows, sheet.rows);

    let text = "# sheet: A\nA1   1\n# rows: r1..r4 r10 r5..r9\n";
    let (sheet, problems) = SheetCells::read(text);
    assert!(problems[0].message.contains("above the cells"));
    assert_eq!(sheet.rows.position("r10"), Some(5));
    let saved = sheet.write(Some(text));
    assert_eq!(saved, "# sheet: A\n# rows: r1..r4 r10 r5..r9\n# cols: c1\nA1   1\n");
}

#[test]
fn ids_given_to_new_rows_are_saved() {
    let text = "# sheet: A\n# rows: r1..r3\n# cols: c1\nA9   1\n";
    let sheet = clean(text);
    assert_eq!(sheet.rows.get(9).unwrap(), "r9");
    assert!(sheet.write(Some(text)).contains("# rows: r1..r9\n"));
}

#[test]
fn headers_are_checked() {
    let first = |text: &str| SheetCells::read(text).1[0].to_string();
    assert_eq!(first("A1 1\n"), "line 1: the `# sheet: <name>` line is missing");
    assert!(first("# sheet: a/b\n").contains("does not allow"));
    let note = "# sheet: A\n# rows: one per month\n";
    assert!(first(note).contains("kept as a note"));
    assert!(
        SheetCells::read(note).0.write(Some(note)).ends_with("# cols: \n# rows: one per month\n")
    );
    assert!(first("# sheet: A\n# rows: r1 r1\n").contains("`r1` is there twice"));
    assert!(first("# sheet: A\n# sheet: B\n").contains("there twice"));
    assert_eq!(SheetCells::read("").1, []);

    for name in ["Plan: B", " padded ", "\"quoted\"", "Größe", "'"] {
        let text = SheetCells::new(name).write(None);
        assert_eq!(SheetCells::read(&text).0.name, name, "{text}");
    }
}

#[test]
fn windows_line_ends_are_kept() {
    let text = "\u{feff}# sheet: Plan\r\n# rows: r1\r\n# cols: c1\r\nA1   =1+1  @calc\r\n";
    let sheet = clean(text);
    assert_eq!(sheet.cells[&pos("A1")].content, Content::Formula("=1+1".into()));
    assert_eq!(sheet.write(Some(text)), text);
}
