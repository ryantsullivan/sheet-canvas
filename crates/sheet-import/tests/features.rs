//! What Excel writes that our exporter never does, in small files made here.

mod support;

use std::io::{Cursor, Write};

use sheet_import::Unreadable;
use sheet_model::book::Files;

const MAIN: &str = r#"xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships""#;
const LINKS: &str = r#"xmlns="http://schemas.openxmlformats.org/package/2006/relationships""#;
const KIND: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// An Excel file made of parts. What a test gives replaces what is there.
struct Xlsx(Vec<(String, String)>);

impl Xlsx {
    /// A workbook with these sheets, each given as what its part holds.
    fn new(sheets: &[(&str, &str)]) -> Self {
        let mut own = Self(Vec::new());
        let (mut list, mut links) = (String::new(), String::new());
        for (i, (name, inside)) in sheets.iter().enumerate() {
            let n = i + 1;
            list += &format!(r#"<sheet name="{name}" sheetId="{n}" r:id="s{n}"/>"#);
            links += &link(&format!("s{n}"), "worksheet", &format!("worksheets/sheet{n}.xml"));
            own = own.part(
                &format!("xl/worksheets/sheet{n}.xml"),
                &format!("<worksheet {MAIN}>{inside}</worksheet>"),
            );
        }
        own.part("_rels/.rels", &rels(&link("w", "officeDocument", "xl/workbook.xml")))
            .part(
                "xl/workbook.xml",
                &format!("<workbook {MAIN}><workbookPr/><sheets>{list}</sheets></workbook>"),
            )
            .part("xl/_rels/workbook.xml.rels", &rels(&links))
    }

    fn part(mut self, name: &str, text: &str) -> Self {
        self.0.retain(|(own, _)| own != name);
        self.0.push((name.into(), text.into()));
        self
    }

    fn change(mut self, name: &str, from: &str, to: &str) -> Self {
        let (_, text) = self.0.iter_mut().find(|(own, _)| own == name).unwrap();
        assert!(text.contains(from), "{text}");
        *text = text.replacen(from, to, 1);
        self
    }

    /// Adds another part that the workbook or a sheet links to.
    fn linked(self, from: &str, id: &str, kind: &str, to: &str, text: &str) -> Self {
        let (folder, file) = from.rsplit_once('/').unwrap();
        let list = format!("{folder}/_rels/{file}.rels");
        let own = if self.0.iter().any(|(name, _)| *name == list) {
            self
        } else {
            self.part(&list, &rels(""))
        };
        own.change(
            &list,
            "</Relationships>",
            &format!("{}</Relationships>", link(id, kind, &format!("/{to}"))),
        )
        .part(to, text)
    }

    fn bytes(&self) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, text) in &self.0 {
            zip.start_file(name.as_str(), zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    /// The files it becomes, which read well, and what is said about it.
    fn read(&self) -> (Files, String) {
        let import = support::import(&self.bytes()).unwrap().with_pivots();
        let files = support::files(&import.book);
        assert_eq!(support::problems(&files), Vec::<String>::new());
        (files, import.notes.join("\n"))
    }
}

fn rels(inside: &str) -> String {
    format!("<Relationships {LINKS}>{inside}</Relationships>")
}

fn link(id: &str, kind: &str, to: &str) -> String {
    format!(r#"<Relationship Id="{id}" Type="{KIND}/{kind}" Target="{to}"/>"#)
}

const BOOK: &str = "xl/workbook.xml";
const SHEET: &str = "xl/worksheets/sheet1.xml";

/// The line of a cell in the file of a sheet, without the spaces that align it.
fn line(files: &Files, sheet: &str, at: &str) -> String {
    let text = &files[&format!("sheets/{sheet}.cells")];
    let own = text.lines().find(|line| line.split(' ').next() == Some(at));
    let own = own.unwrap_or_else(|| panic!("{at} is not in\n{text}"));
    own.split_whitespace().skip(1).collect::<Vec<_>>().join(" ")
}

#[test]
fn shared_formulas_follow_their_cells() {
    let file = Xlsx::new(&[(
        "Plan",
        r#"<sheetData>
        <row r="1"><c r="A1"><v>1</v></c><c r="B1"><f t="shared" ref="B1:B3" si="0">A1*$A$1</f><v>1</v></c></row>
        <row r="2"><c r="A2"><v>2</v></c><c r="B2"><f t="shared" si="0"/><v>2</v></c></row>
        <row r="3"><c r="A3"><v>3</v></c><c r="B3"><f t="shared" si="0"/><v>3</v></c></row>
        <row r="4"><c r="B4"><f>SUM(B1:B3)</f><v>7</v></c></row></sheetData>"#,
    )]);
    let import = support::import(&file.bytes()).unwrap();
    let files = support::files(&import.book);
    assert_eq!(line(&files, "plan", "B1"), "=A1*$A$1 @calc fill:B1:B3");
    // The total in the file is wrong, as when Excel did not calculate it, and that is noticed.
    assert_eq!(support::differing(&import), ["plan!B4 Number(7.0) -> Number(6.0)"]);
}

#[test]
fn formulas_that_fill_cells_and_data_tables() {
    let file = Xlsx::new(&[(
        "Plan",
        r#"<sheetData>
        <row r="1"><c r="A1"><v>1</v></c><c r="B1"><f t="array" ref="B1:B2">A1:A2*2</f><v>2</v></c></row>
        <row r="2"><c r="A2"><v>2</v></c><c r="B2"><v>4</v></c></row>
        <row r="3"><c r="A3"><f>A1:A2</f><v>0</v></c>
          <c r="B3"><f t="dataTable" ref="B3:B3" dt2D="0" dtr="0" r1="A1"/><v>9</v></c></row></sheetData>"#,
    )]);
    let (files, notes) = file.read();
    assert_eq!(line(&files, "plan", "B1"), "=A1:A2*2 @calc");
    assert!(!files["sheets/plan.cells"].contains("B2"), "{}", files["sheets/plan.cells"]);
    // Excel took one value here, without a mark, before formulas could fill cells.
    assert_eq!(line(&files, "plan", "A3"), "=@A1:A2 @calc");
    assert_eq!(line(&files, "plan", "B3"), "9");
    assert!(notes.contains("1 data table"), "{notes}");
}

#[test]
fn tables_and_names_are_what_formulas_read() {
    let file = Xlsx::new(&[("Trips", r#"<sheetData>
        <row r="1"><c r="A1" t="inlineStr"><is><t>Bikes</t></is></c><c r="B1" t="inlineStr"><is><t>Twice</t></is></c></row>
        <row r="2"><c r="A2"><v>4</v></c><c r="B2"><f>Fleet[[#This Row],[Bikes]]*Rate</f><v>8</v></c></row>
        <row r="3"><c r="D3"><v>2</v></c></row></sheetData>"#)])
        .linked(SHEET, "t", "table", "xl/tables/table1.xml", &format!(r#"<table {MAIN} id="1" name="Fleet" displayName="Fleet" ref="A1:B2"><tableColumns count="2"><tableColumn id="1" name="Bikes"/><tableColumn id="2" name="Twice"/></tableColumns></table>"#))
        .change(BOOK, "</workbook>", r#"<definedNames><definedName name="Rate" comment="Agreed">Trips!$D$3</definedName><definedName name="Gone">Trips!#REF!</definedName><definedName name="_xlnm.Print_Area" localSheetId="0">Trips!$A$1</definedName></definedNames></workbook>"#);
    let import = support::import(&file.bytes()).unwrap();
    assert_eq!(support::differing(&import), Vec::<String>::new());
    let files = support::files(&import.book);
    assert_eq!(line(&files, "trips", "B2"), "=[@Bikes]*Rate @calc");
    assert!(files.contains_key("tables/fleet.json"));
    assert!(files["workbook.json"].contains("Agreed"));
    assert!(!files["workbook.json"].contains("Print_Area"));
    assert_eq!(import.notes.len(), 1);
    assert!(import.notes[0].ends_with("Gone."), "{:?}", import.notes);
}

#[test]
fn formulas_on_other_files_keep_their_value() {
    let file = Xlsx::new(&[("Plan", r#"<sheetData><row r="1"><c r="A1"><f>[1]Rates!$B$2*2</f><v>12</v></c><c r="C1"><f t="array" ref="C1:C2">[1]Rates!$B$2:$B$3</f><v>1</v></c><c r="E1"><f>[1]Rates!$B$9</f></c></row><row r="2"><c r="C2"><v>2</v></c></row></sheetData>"#)])
        .change(BOOK, "</workbook>", r#"<externalReferences><externalReference r:id="x"/></externalReferences></workbook>"#)
        .linked(BOOK, "x", "externalLink", "xl/externalLinks/externalLink1.xml", "<externalLink/>")
        .part("xl/externalLinks/_rels/externalLink1.xml.rels", &rels(&format!(r#"<Relationship Id="a" Type="{KIND}/externalLinkPath" Target="file:///shared/Rates%202027.xlsx" TargetMode="External"/>"#)));
    let (files, notes) = file.read();
    assert_eq!((line(&files, "plan", "C1"), line(&files, "plan", "C2")), ("1".into(), "2".into()));
    assert!(notes.contains("has no value for 1 cell") && notes.contains("Plan!E1"), "{notes}");
    assert_eq!(line(&files, "plan", "A1"), "12");
    assert!(files["sheets/plan.cells"].contains("# In Excel: =[Rates 2027.xlsx]Rates!$B$2*2"));
    assert!(notes.contains("Rates 2027.xlsx") && notes.contains("Plan!A1"), "{notes}");
}

#[test]
fn days_that_count_from_1904_are_moved() {
    let styles = format!(
        r#"<styleSheet {MAIN}><cellXfs count="2"><xf/><xf numFmtId="14" applyNumberFormat="1"/></cellXfs></styleSheet>"#
    );
    let file = Xlsx::new(&[("Plan", r#"<sheetData><row r="1"><c r="A1" s="1"><v>0</v></c><c r="B1"><v>0</v></c></row></sheetData>"#)])
        .change(BOOK, "<workbookPr/>", r#"<workbookPr date1904="1"/>"#)
    .linked(BOOK, "y", "styles", "xl/styles.xml", &styles);
    let (files, notes) = file.read();
    assert!(line(&files, "plan", "A1").starts_with("1904-01-01"));
    assert_eq!(line(&files, "plan", "B1"), "0");
    assert!(notes.contains("1904"), "{notes}");
}

#[test]
fn threads_keep_who_said_what() {
    let threads = r#"<ThreadedComments xmlns="http://schemas.microsoft.com/office/spreadsheetml/2018/threadedcomments">
        <threadedComment ref="A1" dT="2026-12-01T09:30:00.00" personId="{P}" id="{1}" done="1"><text>Is this final?</text></threadedComment>
        <threadedComment ref="A1" dT="2026-12-01T10:00:00.00" personId="{Q}" id="{2}" parentId="{1}"><text>It is.</text></threadedComment></ThreadedComments>"#;
    let people = r#"<personList xmlns="http://schemas.microsoft.com/office/spreadsheetml/2018/threadedcomments"><person displayName="Sam" id="{P}"/><person displayName="Kim" id="{Q}"/></personList>"#;
    let file =
        Xlsx::new(&[("Plan", r#"<sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData>"#)])
            .linked(
                SHEET,
                "t",
                "threadedComment",
                "xl/threadedComments/threadedComment1.xml",
                threads,
            )
            .linked(BOOK, "p", "person", "xl/persons/person.xml", people);
    let (files, notes) = file.read();
    let (_, thread) = files.iter().find(|(name, _)| name.starts_with("comments/")).unwrap();
    let thread: serde_json::Value = serde_json::from_str(thread).unwrap();
    assert_eq!(thread["status"], "resolved");
    assert_eq!(thread["comments"][0]["author"]["name"], "Sam");
    assert_eq!(thread["comments"][1]["body"], "It is.");
    assert_eq!(thread["comments"][1]["createdAt"], "2026-12-01T10:00:00Z");
    assert_eq!(notes, "");
}

#[test]
fn rules_come_along_from_both_places_excel_keeps_them() {
    let x14 = r#"xmlns:x14="http://schemas.microsoft.com/office/spreadsheetml/2009/9/main" xmlns:xm="http://schemas.microsoft.com/office/excel/2006/main""#;
    let file = Xlsx::new(&[
        ("Plan", &format!(r#"<sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData>
          <conditionalFormatting sqref="A1:A9"><cfRule type="expression" dxfId="0" priority="2"><formula>A1&gt;5</formula></cfRule></conditionalFormatting>
          <dataValidations count="1"><dataValidation type="whole" operator="between" sqref="A1"><formula1>1</formula1><formula2>10</formula2></dataValidation></dataValidations>
          <extLst><ext {x14}><x14:conditionalFormattings><x14:conditionalFormatting><x14:cfRule type="expression" priority="1"><xm:f>A1=Lists!A1</xm:f><x14:dxf><fill><patternFill><bgColor rgb="FFC6EFCE"/></patternFill></fill></x14:dxf></x14:cfRule><xm:sqref>A1:A9</xm:sqref></x14:conditionalFormatting></x14:conditionalFormattings></ext>
          <ext {x14}><x14:dataValidations count="1"><x14:dataValidation type="list"><x14:formula1><xm:f>Lists!$A$1:$A$3</xm:f></x14:formula1><xm:sqref>B1:B9</xm:sqref></x14:dataValidation></x14:dataValidations></ext></extLst>"#)),
        ("Lists", "<sheetData/>"),
    ])
    .linked(BOOK, "y", "styles", "xl/styles.xml", &format!(r#"<styleSheet {MAIN}><cellXfs count="1"><xf/></cellXfs><dxfs count="1"><dxf><font><b/></font></dxf></dxfs></styleSheet>"#));
    let (files, notes) = file.read();
    assert_eq!(notes, "");
    let settings = files["sheets/plan.json"].replace(char::is_whitespace, "");
    let first = settings.find("Lists!A1").unwrap();
    assert!(first < settings.find("A1>5").unwrap(), "{settings}");
    assert!(settings.contains("Lists!$A$1:$A$3") || settings.contains("Lists!A1:A3"), "{settings}");
    assert!(files["styles.json"].to_lowercase().contains("bold"));
}

#[test]
fn what_cannot_come_along_is_said() {
    let file = Xlsx::new(&[
        ("Plan", r#"<sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData><sheetProtection sheet="1"/><scenarios/><autoFilter ref="A1:A1"/><hyperlinks><hyperlink ref="A1" r:id="h"/></hyperlinks>"#),
        ("Hidden", "<sheetData/>"),
    ])
    .change(BOOK, r#"sheetId="2""#, r#"sheetId="2" state="hidden""#)
    .linked(SHEET, "h", "hyperlink", "xl/none.xml", "")
    .change("xl/worksheets/_rels/sheet1.xml.rels", "\"/xl/none.xml\"", "\"file:///C:/rides.xlsx\" TargetMode=\"External\"")
    .part("xl/vbaProject.bin", "macros")
    .part("xl/pivotTables/pivotTable1.xml", "<pivotTableDefinition/>");
    let (files, notes) = file.read();
    for said in ["macros", "PivotTables", "filters on Plan", "protection of Plan", "1 link"] {
        assert!(notes.contains(said), "{said}: {notes}");
    }
    assert!(files["sheets/plan.cells"].contains("# Link: file:///C:/rides.xlsx"));
    let book = files["workbook.json"].replace(char::is_whitespace, "");
    assert!(book.contains(r#""hidden":true"#), "{book}");
}

#[test]
fn looks_that_the_kit_replaces_are_said() {
    let fonts = r#"<fonts><font><sz val="11"/><name val="Aptos"/></font></fonts><cellXfs><xf fontId="0"/></cellXfs>"#;
    let file = Xlsx::new(&[(
        "Plan",
        r#"<sheetPr><tabColor rgb="FF00FF00"/></sheetPr><sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData>"#,
    )])
    .linked(BOOK, "st", "styles", "xl/styles.xml", &format!("<styleSheet {MAIN}>{fonts}</styleSheet>"));
    let notes = file.read().1;
    for said in ["instead of Aptos.", "Left out the color of 1 sheet tab."] {
        assert!(notes.contains(said), "{notes}");
    }
}

#[test]
fn files_that_cannot_be_read_say_what_to_do() {
    let why = |bytes: &[u8]| support::import(bytes).unwrap_err();
    assert_eq!(why(b"a,b\n1,2\n"), Unreadable::NotExcel);
    assert_eq!(why(b""), Unreadable::NotExcel);
    let old = [0xD0, 0xCF, 0x11, 0xE0, 0, 0];
    assert_eq!(why(&old), Unreadable::Old);
    let locked: Vec<u8> = "EncryptedPackage".bytes().flat_map(|b| [b, 0]).collect();
    assert_eq!(why(&[&old[..], &locked].concat()), Unreadable::Locked);
    let empty = Xlsx::new(&[("Plan", "<sheetData/>")]);
    assert_eq!(why(&empty.part("xl/workbook.bin", "").bytes()), Unreadable::Binary);
    let word = Xlsx(vec![("word/document.xml".into(), "<document/>".into())]);
    assert_eq!(why(&word.bytes()), Unreadable::NotExcel);
    let torn = Xlsx::new(&[("Plan", "<sheetData><row>")]);
    assert!(matches!(why(&torn.bytes()), Unreadable::Broken(_)));
}

#[test]
fn an_array_formula_in_one_cell_stays_in_it() {
    let file = Xlsx::new(&[(
        "Plan",
        r#"<sheetData>
        <row r="1"><c r="A1"><v>1</v></c><c r="B1"><f t="array" ref="B1">A1:A2*2</f><v>2</v></c></row>
        <row r="2"><c r="A2"><v>2</v></c><c r="B2"><v>9</v></c></row>
        <row r="3"><c r="D3"><f t="array" ref="D3:D4">A1:A2*2</f><v>2</v></c></row></sheetData>"#,
    )]);
    let import = support::import(&file.bytes()).unwrap();
    assert_eq!(support::differing(&import), Vec::<String>::new());
    assert_eq!(import.notes.len(), 1);
    assert!(import.notes[0].contains("Plan!D3") && !import.notes[0].contains("B1"));
}

#[test]
fn a_circle_is_named_once() {
    let file = Xlsx::new(&[(
        "Plan",
        r#"<sheetData><row r="1"><c r="A1"><f>B1</f><v>5</v></c><c r="B1"><f>A1</f><v>5</v></c>
        <c r="C1"><f>B1</f><v>5</v></c></row></sheetData>"#,
    )]);
    let import = support::import(&file.bytes()).unwrap();
    let found = support::compare(&import, &support::open(&support::files(&import.book)));
    let named = found.different.iter().filter(|one| !one.follows);
    assert_eq!(named.map(|one| one.at.cell.to_string()).collect::<Vec<_>>(), ["A1"]);
    assert_eq!(found.different.len(), 3);
}

#[test]
fn names_with_other_letters_are_spelled_plainly() {
    let file = Xlsx::new(&[(
        "Plan",
        r#"<sheetData><row r="1"><c r="A1"><v>4</v></c><c r="B1"><f>Größe*2</f><v>8</v></c></row></sheetData>"#,
    )])
    .change(BOOK, "</workbook>", r#"<definedNames><definedName name="Größe">Plan!$A$1</definedName></definedNames></workbook>"#);
    let (files, notes) = file.read();
    assert_eq!(line(&files, "plan", "B1"), "=Groesse*2 @calc");
    assert!(files["workbook.json"].contains("Groesse"));
    assert!(notes.contains("Größe is now Groesse"), "{notes}");
    assert_eq!(support::differing(&support::import(&file.bytes()).unwrap()), Vec::<String>::new());
}

#[test]
fn the_workbook_can_be_anywhere_in_the_file() {
    let mut file = Xlsx::new(&[("Plan", "<sheetData><row><c><v>3</v></c></row></sheetData>")]);
    for (name, text) in &mut file.0 {
        *name = name.replace("workbook.xml", "book2.xml");
        *text = text.replace("xl/workbook.xml", "xl/book2.xml");
    }
    assert_eq!(line(&file.read().0, "plan", "A1"), "3");
}

#[test]
fn sizes_links_and_looks_of_whole_rows() {
    let file = Xlsx::new(&[(
        "Days",
        r##"<sheetFormatPr defaultColWidth="2.7" defaultRowHeight="30" customHeight="1"/><cols><col min="2" max="2" width="20" customWidth="1"/></cols>
        <sheetData><row r="1" s="1" customFormat="1"><c r="A1"><v>1</v></c><c r="D1"><v>1</v></c></row></sheetData>
        <conditionalFormatting sqref="A1:A9"><cfRule type="expression" dxfId="0" priority="1" stopIfTrue="1"><formula>A1&gt;5</formula></cfRule><cfRule type="expression" dxfId="0" priority="2"><formula>A1&gt;2</formula></cfRule></conditionalFormatting>
        <hyperlinks><hyperlink ref="A1" location="Days!D1"/><hyperlink ref="D1" location="Total"/></hyperlinks>"##,
    )])
    .change(BOOK, "</sheets>", "</sheets><definedNames><definedName name=\"Total\">Days!$A$1</definedName></definedNames>")
    .linked(BOOK, "y", "styles", "xl/styles.xml", &format!(r#"<styleSheet {MAIN}><fills><fill/><fill><patternFill patternType="solid"><fgColor rgb="FFFFFF00"/></patternFill></fill></fills><cellXfs count="2"><xf/><xf fillId="1" applyFill="1"/></cellXfs><dxfs count="1"><dxf><font><b/></font></dxf></dxfs></styleSheet>"#));
    let (files, notes) = file.read();
    let sheet: serde_json::Value = serde_json::from_str(&files["sheets/days.json"]).unwrap();
    let columns = sheet["columns"].as_array().unwrap();
    assert_eq!(columns.len(), 3, "{sheet}");
    assert_eq!((&columns[2]["range"], &columns[2]["size"]), (&"C:D".into(), &19.into()), "{sheet}");
    assert_eq!(sheet["rows"][0]["size"], 40, "{sheet}");
    assert!(files["sheets/days.cells"].contains("link:#Days!D1"), "{}", files["sheets/days.cells"]);
    // The name of some cells is where they are.
    assert!(files["sheets/days.cells"].contains("link:#Days!A1"), "{}", files["sheets/days.cells"]);
    assert!(!notes.contains("1 link"), "{notes}");
    for said in ["whole rows", "Days!A1:A9"] {
        assert!(notes.contains(said), "{said}: {notes}");
    }
}

/// A sheet with a chart of one kind, whose one series reads `values`.
fn charted(sheets: &[(&str, &str)], on: usize, kind: &str, values: &str) -> Xlsx {
    let chart = format!(
        r#"<chartSpace><chart><plotArea><{kind}><barDir val="bar"/><ser><val><numRef><f>{values}</f></numRef></val></ser><axId val="1"/><axId val="2"/></{kind}><catAx><axId val="1"/><scaling><orientation val="minMax"/></scaling></catAx><valAx><axId val="2"/></valAx></plotArea></chart></chartSpace>"#
    );
    let drawing = r#"<wsDr xmlns:r="r"><twoCellAnchor><from><col>1</col><colOff>0</colOff><row>1</row><rowOff>0</rowOff></from><to><col>6</col><colOff>0</colOff><row>12</row><rowOff>0</rowOff></to><graphicFrame><nvGraphicFramePr><cNvPr id="2" name="Chart 1"/></nvGraphicFramePr><graphic><graphicData><chart r:id="c"/></graphicData></graphic></graphicFrame></twoCellAnchor></wsDr>"#;
    Xlsx::new(sheets)
        .linked(
            &format!("xl/worksheets/sheet{on}.xml"),
            "d",
            "drawing",
            "xl/drawings/drawing1.xml",
            drawing,
        )
        .linked("xl/drawings/drawing1.xml", "c", "chart", "xl/charts/chart1.xml", &chart)
}

#[test]
fn a_waterfall_of_excel_comes_along() {
    let row = |n: u32, v: i32| format!(r#"<row r="{n}"><c r="B{n}"><v>{v}</v></c></row>"#);
    let rows = [(1, 9), (2, 100), (3, -30), (4, 70)].map(|(n, v)| row(n, v)).concat();
    let sheet = format!(r#"<sheetData>{rows}</sheetData><drawing r:id="d"/>"#);
    let drawing = r#"<wsDr xmlns:r="r"><twoCellAnchor><from><col>3</col><colOff>0</colOff><row>1</row><rowOff>0</rowOff></from><to><col>9</col><colOff>0</colOff><row>12</row><rowOff>0</rowOff></to><AlternateContent><Choice><graphicFrame><nvGraphicFramePr><cNvPr id="2" name="Chart 1"/></nvGraphicFramePr><graphic><graphicData><chart r:id="c"/></graphicData></graphic></graphicFrame></Choice><Fallback><sp/></Fallback></AlternateContent></twoCellAnchor></wsDr>"#;
    let space = |kind: &str| {
        format!(
            r#"<cx:chartSpace xmlns:cx="cx"><cx:chartData><cx:data id="0"><cx:strDim type="cat"><cx:f>_xlchart.v1.0</cx:f></cx:strDim><cx:numDim type="val"><cx:f>_xlchart.v1.1</cx:f></cx:numDim></cx:data></cx:chartData><cx:chart><cx:title><cx:tx><cx:txData><cx:v>From April to June</cx:v></cx:txData></cx:tx></cx:title><cx:plotArea><cx:plotAreaRegion><cx:series layoutId="{kind}" uniqueId="a"><cx:tx><cx:txData><cx:f>Plan!$B$1</cx:f><cx:v>9</cx:v></cx:txData></cx:tx><cx:dataLabels pos="outEnd"><cx:visibility seriesName="0" categoryName="0" value="1"/></cx:dataLabels><cx:dataId val="0"/><cx:layoutPr><cx:subtotals><cx:idx val="0"/><cx:idx val="2"/></cx:subtotals></cx:layoutPr></cx:series></cx:plotAreaRegion><cx:axis id="0"><cx:catScaling gapWidth="0.5"/></cx:axis><cx:axis id="1"><cx:valScaling min="0" max="150"/></cx:axis></cx:plotArea><cx:legend pos="t"/></cx:chart></cx:chartSpace>"#
        )
    };
    let names = r#"<definedNames><definedName name="_xlchart.v1.0" hidden="1">Plan!$A$2:$A$4</definedName><definedName name="_xlchart.v1.1" hidden="1">Plan!$B$2:$B$4</definedName></definedNames></workbook>"#;
    let file = |kind: &str| {
        Xlsx::new(&[("Plan", &sheet)])
            .change(BOOK, "</workbook>", names)
            .linked("xl/worksheets/sheet1.xml", "d", "drawing", "xl/drawings/drawing1.xml", drawing)
            .linked(
                "xl/drawings/drawing1.xml",
                "c",
                "chartEx",
                "xl/charts/chartEx1.xml",
                &space(kind),
            )
    };
    let (files, notes) = file("waterfall").read();
    let path = files.keys().find(|name| name.starts_with("charts/")).unwrap();
    let chart = json(&files, path);
    assert_eq!(chart["type"], "waterfall", "{notes}");
    assert_eq!((&chart["title"], &chart["legend"]), (&"From April to June".into(), &"top".into()));
    assert_eq!(chart["categories"], "Plan!A2:A4");
    let series = serde_json::json!([{ "name": { "ref": "Plan!B1" }, "values": "Plan!B2:B4",
        "labels": true, "totals": ["Plan!B2", "Plan!B4"] }]);
    assert_eq!(chart["series"], series);
    assert_eq!(chart["axes"]["value"], serde_json::json!({ "min": 0, "max": 150 }));
    assert!(!notes.contains("chart"), "{notes}");
    let (files, notes) = file("treemap").read();
    assert!(!files.keys().any(|name| name.starts_with("charts/")));
    assert!(notes.contains("Chart 1 on Plan, a treemap"), "{notes}");
}

#[test]
fn charts_read_the_cells_they_read_in_excel() {
    let sheets = [("North", "<sheetData/>"), ("South", "<sheetData/>")];
    let names = r#"<definedNames><definedName name="Sales" localSheetId="0">North!$A$1:$A$5</definedName><definedName name="Sales" localSheetId="1">South!$A$1:$A$5</definedName></definedNames></workbook>"#;
    let file = charted(&sheets, 2, "barChart", "South!Sales").change(BOOK, "</workbook>", names);
    let (files, notes) = file.read();
    let (_, chart) = files.iter().find(|(name, _)| name.starts_with("charts/")).unwrap();
    assert!(chart.contains("South!A1:A5"), "{chart}");
    assert!(notes.contains("bottom up"), "{notes}");

    // A name with letters of another language has no quotes in the file.
    let (files, notes) =
        charted(&[("Übersicht", "<sheetData/>")], 1, "barChart", "Übersicht!$A$1:$A$4")
            .change("xl/drawings/drawing1.xml", "<col>6</col>", "<col>4294967295</col>")
            .read();
    let (_, chart) = files.iter().find(|(name, _)| name.starts_with("charts/")).unwrap();
    assert!(chart.contains("'Übersicht'!A1:A4") && chart.contains("480"), "{chart} {notes}");

    for gone in ["'[1]My plan'!$B$2:$B$9", "West!$A$1:$A$5"] {
        let (files, notes) = charted(&sheets, 1, "barChart", gone).read();
        assert!(!files.keys().any(|name| name.starts_with("charts/")), "{gone}: {files:?}");
        assert!(notes.contains("Left out charts: Chart 1 on North"), "{notes}");
    }
}

#[test]
fn an_array_that_claims_the_whole_sheet_costs_nothing() {
    let file = Xlsx::new(&[(
        "Plan",
        r#"<sheetData><row r="1"><c r="A1"><f t="array" ref="A1:XFD1048576">RAND()</f><v>0.5</v></c><c r="B1"><v>0.5</v></c></row></sheetData>"#,
    )]);
    let import = support::import(&file.bytes()).unwrap();
    let found = support::compare(&import, &support::open(&support::files(&import.book)));
    assert_eq!((found.moving, found.different.len()), (2, 0));
}

#[test]
fn rules_on_days_from_1904_move_with_them() {
    let styles = format!(
        r#"<styleSheet {MAIN}><cellXfs count="2"><xf/><xf numFmtId="14" applyNumberFormat="1"/></cellXfs><dxfs count="1"><dxf><font><b/></font></dxf></dxfs></styleSheet>"#
    );
    let rule = |at: &str| {
        format!(
            r#"<conditionalFormatting sqref="{at}"><cfRule type="cellIs" operator="lessThan" dxfId="0" priority="1"><formula>100</formula></cfRule></conditionalFormatting>"#
        )
    };
    let sheet = format!(
        r#"<sheetData><row r="1"><c r="A1" s="1"><v>90</v></c><c r="B1"><v>90</v></c></row></sheetData>{}{}"#,
        rule("A1:A9"),
        rule("B1:B9")
    );
    let file = Xlsx::new(&[("Plan", &sheet)])
        .change(BOOK, "<workbookPr/>", r#"<workbookPr date1904="1"/>"#)
        .linked(BOOK, "y", "styles", "xl/styles.xml", &styles);
    let sheet: serde_json::Value =
        serde_json::from_str(&file.read().0["sheets/plan.json"]).unwrap();
    let rules = sheet["conditional"].as_array().unwrap();
    assert!(rules[0].to_string().contains("1562"), "{sheet}");
    assert!(rules[1].to_string().contains("100"), "{sheet}");
}

#[test]
fn scenarios_change_the_cells_they_change_in_excel() {
    let input = |at: &str, val: &str| format!(r#"<inputCells r="{at}" val="{val}"/>"#);
    let one = |name: &str, inside: &str| {
        format!(r#"<scenario name="{name}" count="1">{inside}</scenario>"#)
    };
    let first = [
        one("base", &input("A1", "5")),
        one(
            "Best",
            &(input("A1", "7") + &input("B1", "High") + &input("C1", "TRUE") + &input("D9", "3")),
        ),
        one("Typed over", &input("A2", "7")),
        one("Emptied", &input("A1", "")),
        one("Gone", r#"<inputCells r="A1" deleted="1" val="2"/>"#),
        one("As it is", &input("A1", "1")),
    ];
    let first = format!(
        r#"<sheetData><row r="1"><c r="A1"><v>1</v></c><c r="B1" t="str"><v>Low</v></c><c r="C1" t="b"><v>0</v></c></row><row r="2"><c r="A2"><f>A1*2</f><v>2</v></c></row></sheetData><scenarios>{}</scenarios>"#,
        first.concat()
    );
    let second = format!(
        r#"<sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData><scenarios>{}</scenarios>"#,
        one("Base", &input("A1", "1"))
            + &one("BEST", &input("A1", "9"))
            + &one("As it is", &input("E9", ""))
    );
    let names = r#"<definedNames><definedName name="Rate">Plan!$A$1</definedName></definedNames></workbook>"#;
    let file =
        Xlsx::new(&[("Plan", &first), ("Costs", &second)]).change(BOOK, "</workbook>", names);
    let (files, notes) = file.read();
    let live = support::open(&files);
    let all: Vec<_> = live.scenarios();
    let names: Vec<&str> = all.iter().map(|own| &own.name[..]).collect();
    assert_eq!(names, ["As it is", "Base from Excel", "Best"]);
    assert!(all.iter().all(|own| own.problems.is_empty()), "{all:?}");
    let best: Vec<String> = all[2]
        .inputs
        .iter()
        .map(|own| format!("{}!{} {:?}", own.sheet, own.cell, own.content))
        .collect();
    let there = [
        "plan!A1 Number(7.0)",
        "plan!B1 Text(\"High\")",
        "plan!C1 Bool(true)",
        "plan!D9 Number(3.0)",
        "costs!A1 Number(9.0)",
    ];
    assert_eq!(best, there);
    assert!(
        files["scenarios/best.json"].contains(r#""ref": "Rate""#),
        "{}",
        files["scenarios/best.json"]
    );
    for said in [
        "Typed over (it types over a formula)",
        "Emptied (it empties a cell)",
        "Gone (one of its cells is gone)",
        "other values than the cells on Plan",
    ] {
        assert!(notes.contains(said), "{said}: {notes}");
    }
}

#[test]
fn a_scenario_gives_days_as_the_file_counts_them() {
    let sheet = r#"<sheetData><row r="1"><c r="A1" s="1"><v>1000</v></c></row></sheetData><scenarios><scenario name="Late"><inputCells r="A1" val="1010"/></scenario></scenarios>"#;
    let styles =
        format!(r#"<styleSheet {MAIN}><cellXfs><xf/><xf numFmtId="14"/></cellXfs></styleSheet>"#);
    let file = Xlsx::new(&[("Plan", sheet)])
        .linked(BOOK, "st", "styles", "xl/styles.xml", &styles)
        .change(BOOK, "<workbookPr/>", r#"<workbookPr date1904="1"/>"#);
    let (files, _) = file.read();
    assert!(line(&files, "plan", "A1").starts_with("1906-09-27"));
    assert!(
        files["scenarios/late.json"].contains("1906-10-07"),
        "{}",
        files["scenarios/late.json"]
    );
}

/// The scenarios of a workbook with these cells, with what each of them types, and the notes.
fn cases(cells: &str, scenarios: &str) -> (Vec<String>, String) {
    let sheet = format!("<sheetData>{cells}</sheetData><scenarios>{scenarios}</scenarios>");
    let styles = format!(
        r#"<styleSheet {MAIN}><cellXfs><xf/><xf numFmtId="14"/><xf numFmtId="49"/></cellXfs></styleSheet>"#
    );
    let file = Xlsx::new(&[("Plan", &sheet)])
        .linked(BOOK, "st", "styles", "xl/styles.xml", &styles)
        .change(BOOK, "<workbookPr/>", r#"<workbookPr date1904="1"/>"#);
    let (files, notes) = file.read();
    let all = support::open(&files).scenarios().into_iter().map(|own| {
        assert!(own.problems.is_empty(), "{own:?}");
        let inputs =
            own.inputs.iter().map(|own| format!(" {}={:?}", own.cell, own.content.input()));
        format!("{}:{}", own.name, inputs.collect::<String>())
    });
    (all.collect(), notes)
}

#[test]
fn a_scenario_types_what_excel_would_read_in_the_cell() {
    let cells = r#"<row r="1"><c r="A1" t="str"><v>TBD</v></c><c r="B1" s="1"/><c r="C1" s="2"/><c r="D1" t="e"><v>#N/A</v></c><c r="F1" s="1" t="str"><v>TBD</v></c><c r="G1" s="1"/></row>"#;
    let (all, notes) = cases(
        cells,
        r##"<scenario name="Low"><inputCells r="A1" val="120"/><inputCells r="B1" val="1010"/><inputCells r="C1" val="007"/><inputCells r="D1" val="#N/A"/><inputCells r="E1" val=""/><inputCells r="F1" val="1010"/><inputCells r="G1" val="-2000"/></scenario>
        <scenario name="Missing"><inputCells r="A1" val="#N/A"/></scenario>"##,
    );
    let there = r#"Low: A1=Value(Number(120.0)) B1=Value(Number(2472.0)) C1=Value(Text("007")) F1=Value(Number(2472.0)) G1=Value(Number(-538.0))"#;
    assert_eq!(all, [there]);
    assert!(notes.contains("Missing (it types an error)"), "{notes}");
}

#[test]
fn a_deleted_input_of_an_export_takes_only_its_own_scenario_along() {
    let (all, notes) = cases(
        r#"<row r="1"><c r="A1"><v>1</v></c></row>"#,
        r#"<scenario name="Base" comment="The workbook as it was exported."><inputCells r="A1" val="1"/><inputCells r="A2" deleted="1" val="2"/><inputCells r="A2" deleted="1" val="3"/></scenario>
        <scenario name="First"><inputCells r="A1" val="5"/><inputCells r="A2" deleted="1" val="3"/><inputCells r="A2" deleted="1" val="2"/></scenario>
        <scenario name="Second"><inputCells r="A2" deleted="1" val="3"/><inputCells r="A2" deleted="1" val="3"/><inputCells r="A1" val="1"/></scenario>"#,
    );
    assert_eq!(all, ["First: A1=Value(Number(5.0))"]);
    assert!(notes.contains("Second (one of its cells is gone)"), "{notes}");
    assert!(!notes.contains("Base"), "{notes}");
}

#[test]
fn a_base_from_excel_does_not_meet_another_of_its_name() {
    let (all, _) = cases(
        r#"<row r="1"><c r="A1"><v>1</v></c></row>"#,
        r#"<scenario name="Base"><inputCells r="A1" val="3"/></scenario><scenario name="Base from Excel"><inputCells r="A1" val="4"/></scenario>"#,
    );
    let there =
        ["Base from Excel 2: A1=Value(Number(3.0))", "Base from Excel: A1=Value(Number(4.0))"];
    assert_eq!(all, there);
}

/// The cells of a sheet from a first one on, each a number, a text, or a formula with its value after `|`.
fn cells_from((top, left): (u32, u32), rows: &[&[&str]]) -> String {
    let mut out = String::from("<sheetData>");
    for (row, cells) in (top..).zip(rows) {
        out += &format!(r#"<row r="{row}">"#);
        for (col, value) in (left..).zip(*cells).filter(|(_, value)| !value.is_empty()) {
            let at = sheet_model::CellPos::new(row, col);
            out += &match (value.strip_prefix('='), value.parse::<f64>()) {
                (Some(formula), _) => {
                    let (formula, value) = formula.split_once('|').unwrap();
                    format!(r#"<c r="{at}"><f>{formula}</f><v>{value}</v></c>"#)
                }
                (_, Ok(_)) => format!(r#"<c r="{at}"><v>{value}</v></c>"#),
                _ => format!(r#"<c r="{at}" t="inlineStr"><is><t>{value}</t></is></c>"#),
            };
        }
        out += "</row>";
    }
    out + "</sheetData>"
}

/// The sheet `Rides` with these rows, and `Sums` with those from a cell on.
fn grids(rides: &[&[&str]], at: (u32, u32), sums: &[&[&str]]) -> Xlsx {
    Xlsx::new(&[("Rides", &cells_from((1, 1), rides)), ("Sums", &cells_from(at, sums))])
}

const RIDES: [&[&str]; 5] = [
    &["Town", "Bike", "Rides"],
    &["Pier", "Cargo", "4"],
    &["Mill", "City", "3"],
    &["Pier", "City", "5"],
    &["Mill", "Cargo", "0"],
];
const FIELDS: &str = r#"<cacheField name="Town"><sharedItems><s v="Pier"/><s v="Mill"/></sharedItems></cacheField><cacheField name="Bike"><sharedItems><s v="Cargo"/><s v="City"/></sharedItems></cacheField><cacheField name="Rides"><sharedItems/></cacheField>"#;
const RANGE: &str = r#"<worksheetSource ref="A1:C5" sheet="Rides"/>"#;
/// Fields as Excel writes them by itself, with Town in the rows.
const TOWNS: &str = r#"<pivotFields><pivotField axis="axisRow" showAll="0"><items><item x="1"/><item x="0"/><item t="default"/></items></pivotField><pivotField showAll="0"/><pivotField dataField="1" showAll="0"/></pivotFields><rowFields><field x="0"/></rowFields>"#;
const SUM: &str = r#"<dataFields><dataField name="Sum of Rides" fld="2"/></dataFields>"#;

impl Xlsx {
    /// Puts a PivotTable on the sheet `Sums`.
    fn pivot(self, name: &str, from: &str, fields: &str, place: &str, inside: &str) -> Self {
        let part = format!("xl/pivotTables/{name}.xml");
        let text = format!(
            r#"<pivotTableDefinition {MAIN} name="{name}"><location {place}/>{inside}</pivotTableDefinition>"#
        );
        let cache = format!(
            r#"<pivotCacheDefinition {MAIN}><cacheSource type="worksheet">{from}</cacheSource><cacheFields>{fields}</cacheFields></pivotCacheDefinition>"#
        );
        self.linked("xl/worksheets/sheet2.xml", name, "pivotTable", &part, &text).linked(
            &part,
            "c",
            "pivotCacheDefinition",
            &format!("xl/pivotCache/{name}.xml"),
            &cache,
        )
    }
}

const SHOWN: [&[&str]; 4] =
    [&["Row Labels", "Sum of Rides"], &["Mill", "3"], &["Pier", "9"], &["Grand Total", "12"]];

fn json(files: &Files, name: &str) -> serde_json::Value {
    let text = files.get(name).unwrap_or_else(|| panic!("{name} is not in {:?}", files.keys()));
    serde_json::from_str(text).unwrap()
}

#[test]
fn a_pivot_table_becomes_a_pivot_over_a_table() {
    let place = r#"ref="B3:C6" firstHeaderRow="1" firstDataRow="1" firstDataCol="1""#;
    let inside = format!("{TOWNS}{SUM}");
    let file = grids(&RIDES, (3, 2), &SHOWN).pivot("PivotTable 1", RANGE, FIELDS, place, &inside);
    let (files, notes) = file.read();
    let table = json(&files, "tables/rides.json");
    assert_eq!((&table["name"], &table["ref"]), (&"Rides".into(), &"Rides!A1:C5".into()));
    let pivot = json(&files, "pivots/pivottable-1.json");
    let expected = serde_json::json!({
        "version": 1, "name": pivot["name"], "source": "Rides", "at": "Sums!B3", "totals": true,
        "rows": [{ "column": "Town" }],
        "values": [{ "column": "Rides", "as": "sum", "label": "Sum of Rides", "format": "general" }],
    });
    assert_eq!(pivot, expected);
    assert!(!files["sheets/sums.cells"].contains("Mill"), "{}", files["sheets/sums.cells"]);
    assert!(notes.contains("became pivots") && notes.contains("Rides!A1:C5 as Rides"), "{notes}");
    assert!(!notes.contains("came as the values"), "{notes}");

    // As it follows its data, a name works as well as a range, and whole columns end with their rows.
    let whole = r#"<worksheetSource ref="A1:C1048576" sheet="Rides"/>"#;
    let named = grids(&RIDES, (3, 2), &SHOWN)
        .pivot("P", r#"<worksheetSource name="Log"/>"#, FIELDS, place, &inside)
        .change(BOOK, "</sheets>", "</sheets><definedNames><definedName name=\"Log\">Rides!$A$1:$C$5</definedName></definedNames>");
    let whole = grids(&RIDES, (3, 2), &SHOWN).pivot("P", whole, FIELDS, place, &inside);
    for file in [named, whole] {
        let (files, notes) = file.read();
        assert_eq!(json(&files, "tables/rides.json")["ref"], "Rides!A1:C5", "{notes}");
        assert_eq!(json(&files, "pivots/p.json")["at"], "Sums!B3");
    }
}

#[test]
fn what_a_pivot_table_filters_comes_along() {
    let shown: [&[&str]; 5] = [
        &["Bike", "City"],
        &[],
        &["Row Labels", "Sum of Rides"],
        &["Pier", "5"],
        &["Grand Total", "5"],
    ];
    let place = r#"ref="B3:C5" firstHeaderRow="1" firstDataRow="1" firstDataCol="1" rowPageCount="1" colPageCount="1""#;
    let page = TOWNS
        .replace(r#"<item x="1"/>"#, r#"<item h="1" x="1"/>"#)
        .replace(r#"<pivotField showAll="0"/>"#, r#"<pivotField axis="axisPage" showAll="0"><items><item x="0"/><item x="1"/></items></pivotField>"#);
    let page =
        format!(r#"{page}<pageFields><pageField fld="1" item="1" hier="-1"/></pageFields>{SUM}"#);
    let (files, notes) =
        grids(&RIDES, (1, 2), &shown).pivot("P", RANGE, FIELDS, place, &page).read();
    assert!(!notes.contains("came as the values"), "{notes}");
    let expected = serde_json::json!([
        { "column": "Bike", "op": "equal", "value": { "ref": "Sums!C1" } },
        { "column": "Town", "op": "equal", "value": "Pier" },
    ]);
    assert_eq!(json(&files, "pivots/p.json")["filters"], expected);
    assert!(line(&files, "sums", "C1").contains("City"));
}

#[test]
fn a_pivot_reads_the_name_that_belongs_to_its_sheet() {
    let place = r#"ref="B3:C6" firstHeaderRow="1" firstDataRow="1" firstDataCol="1""#;
    let from = r#"<worksheetSource name="Log" sheet="Sums"/>"#;
    let rows = "Rides!$A$1:$C$5";
    let names = format!(
        r#"</sheets><definedNames><definedName name="Log" localSheetId="0">Rides!$A$1:$C$4</definedName><definedName name="Log" localSheetId="1">{rows}</definedName></definedNames>"#
    );
    let inside = format!("{TOWNS}{SUM}");
    let file = grids(&RIDES, (3, 2), &SHOWN).pivot("P", from, FIELDS, place, &inside);
    let (files, notes) = file.change(BOOK, "</sheets>", &names).read();
    assert!(files.contains_key("pivots/p.json"), "{notes}");
    assert_eq!(json(&files, "tables/rides.json")["ref"], "Rides!A1:C5");
}

#[test]
fn two_pivot_tables_share_the_table_of_whole_columns() {
    let whole = r#"<worksheetSource ref="A1:C1048576" sheet="Rides"/>"#;
    let twice = SHOWN.map(|row| [row[0], row[1], "", row[0], row[1]]);
    let twice: Vec<&[&str]> = twice.iter().map(|row| &row[..]).collect();
    let place = r#"ref="B3:C6" firstHeaderRow="1" firstDataRow="1" firstDataCol="1""#;
    let inside = format!("{TOWNS}{SUM}");
    let file = grids(&RIDES, (3, 2), &twice).pivot("P", whole, FIELDS, place, &inside).pivot(
        "Q",
        whole,
        FIELDS,
        &place.replace("B3:C6", "E3:F6"),
        &inside,
    );
    let (files, notes) = file.read();
    assert_eq!(json(&files, "pivots/p.json")["source"], "Rides", "{notes}");
    assert_eq!(json(&files, "pivots/q.json")["source"], "Rides", "{notes}");
}

#[test]
fn a_chart_over_a_pivot_table_grows_with_the_pivot() {
    let place = r#"ref="B3:C6" firstHeaderRow="1" firstDataRow="1" firstDataCol="1""#;
    let (rides, sums) = (cells_from((1, 1), &RIDES), cells_from((3, 2), &SHOWN));
    let sheets = [("Rides", &*rides), ("Sums", &*sums)];
    let sum = SUM.replace("Sum of Rides", "Sum [net]");
    for (cells, reads) in [("$C$4:$C$5", "P[Sum '[net']]"), ("$C$4:$C$4", "Sums!C4")] {
        let file = charted(&sheets, 2, "barChart", &format!("Sums!{cells}"));
        let file = file.pivot("P", RANGE, FIELDS, place, &format!("{TOWNS}{sum}"));
        let (files, notes) = file.read();
        let chart = files.keys().find(|name| name.starts_with("charts/")).unwrap();
        assert_eq!(json(&files, chart)["series"][0]["values"], reads, "{notes}");
        assert_eq!(notes.contains("draw only some cells"), reads == "Sums!C4", "{notes}");
    }

    // The name of a series goes with its column, which another town could move.
    let file = charted(&sheets, 2, "barChart", "Sums!$C$4:$C$5")
        .change("xl/charts/chart1.xml", "<ser>", "<ser><tx><strRef><f>Sums!$C$3</f></strRef></tx>")
        .pivot("P", RANGE, FIELDS, place, &format!("{TOWNS}{SUM}"));
    let (files, notes) = file.read();
    let chart = files.keys().find(|name| name.starts_with("charts/")).unwrap();
    assert_eq!(json(&files, chart)["series"][0]["name"], "Sum of Rides", "{notes}");
}

#[test]
fn what_a_person_named_stays_and_a_missing_name_stays_missing() {
    let place = r#"ref="B3:C6" firstHeaderRow="1" firstDataRow="1" firstDataCol="1""#;
    let sums: [&[&str]; 4] =
        [&["Which town", "Sum of Rides", "", "=SUM(Rides)|0"], SHOWN[1], SHOWN[2], SHOWN[3]];
    let gone =
        r#"</sheets><definedNames><definedName name="Rides">#REF!</definedName></definedNames>"#;
    let file = grids(&RIDES, (3, 2), &sums)
        .pivot("P", RANGE, FIELDS, place, &format!("{TOWNS}{SUM}"))
        .change("xl/pivotTables/P.xml", r#"name="P""#, r#"name="P" rowHeaderCaption="Which town""#)
        .change(BOOK, "</sheets>", gone);
    let (files, notes) = file.read();
    let pivot = json(&files, "pivots/p.json");
    assert_eq!(pivot["rows"][0]["label"], "Which town", "{notes}");
    // A name that Excel only took with a space behind it, and numbers without a format.
    let spaced = SUM.replace("Sum of Rides", "Which town ");
    let spaced = grids(&RIDES, (3, 2), &sums)
        .pivot("P", RANGE, FIELDS, place, &format!("{TOWNS}{spaced}"))
        .change("xl/pivotTables/P.xml", r#"name="P""#, r#"name="P" rowHeaderCaption="Which town""#);
    let value = &json(&spaced.read().0, "pivots/p.json")["values"][0];
    assert_eq!(value["format"], "general");
    assert_eq!(value["label"], "Which town ");
    // A range from a damaged file costs nothing.
    let wide = r#"ref="A1:XFD1048576" firstHeaderRow="1" firstDataRow="1" firstDataCol="1""#;
    let across = format!(r#"{TOWNS}<colFields><field x="1"/></colFields>{SUM}"#);
    let wide = grids(&RIDES, (3, 2), &SHOWN).pivot("P", RANGE, FIELDS, wide, &across);
    assert!(wide.read().1.contains("came as the values"));
    // The cells show another header in a layout that leaves it out.
    let tabular = grids(&RIDES, (3, 2), &[&["Town", "Sum of Rides"], SHOWN[1], SHOWN[2], SHOWN[3]])
        .pivot("P", RANGE, FIELDS, place, &format!("{TOWNS}{SUM}"))
        .change("xl/pivotTables/P.xml", r#"name="P""#, r#"name="P" rowHeaderCaption="Which town""#);
    assert!(json(&tabular.read().0, "pivots/p.json")["rows"][0]["label"].is_null());
    // The formula shows an error, and never the sum of a table that happens to have the name.
    assert_eq!(pivot["source"], "Rides_2");
}

#[test]
fn days_across_a_pivot_table_keep_their_look_or_stay() {
    let rides: [&[&str]; 3] =
        [&["Town", "Bike", "Rides"], &["Pier", "46113", "4"], &["Pier", "46143", "3"]];
    let shown: [&[&str]; 3] = [&["Sum", "Bike"], &["Town", "46113", "46143"], &["Pier", "4", "3"]];
    let fields = r#"<pivotFields><pivotField axis="axisRow" showAll="0"/><pivotField axis="axisCol" showAll="0"/><pivotField dataField="1" showAll="0"/></pivotFields><rowFields><field x="0"/></rowFields><rowItems><i/></rowItems><colFields><field x="1"/></colFields><colItems><i/></colItems>"#;
    let place = r#"ref="B3:D5" firstHeaderRow="1" firstDataRow="2" firstDataCol="1""#;
    let range = RANGE.replace("C5", "C3");
    let file = |code: &str| {
        let styles = format!(
            r#"<styleSheet {MAIN}><numFmts><numFmt numFmtId="170" formatCode="{code}"/></numFmts><fonts><font/></fonts><fills><fill/></fills><borders><border/></borders><cellXfs><xf/><xf numFmtId="170" applyNumberFormat="1"/></cellXfs></styleSheet>"#
        );
        grids(&rides, (3, 2), &shown)
            .pivot("P", &range, FIELDS, place, &format!("{fields}{SUM}"))
            .linked(BOOK, "look", "styles", "xl/styles.xml", &styles)
            .change(SHEET, r#"r="B2""#, r#"r="B2" s="1""#)
            .change(SHEET, r#"r="B3""#, r#"r="B3" s="1""#)
            .change("xl/worksheets/sheet2.xml", r#"r="C4""#, r#"r="C4" s="1""#)
            .change("xl/worksheets/sheet2.xml", r#"r="D4""#, r#"r="D4" s="1""#)
            .read()
    };
    let (files, notes) = file("yyyy\\-mm\\-dd");
    assert!(files.contains_key("pivots/p.json"), "{notes}");
    let (files, notes) = file("mmm\\-yy");
    assert!(!files.contains_key("pivots/p.json") && notes.contains("another number format"));
}

#[test]
fn a_look_beside_a_pivot_table_stays() {
    let across = [
        &["Sum of Rides", "Bike"][..],
        &["Town", "Cargo", "City"],
        &["Mill", "0", "3"],
        &["Pier", "4", "5"],
    ];
    let fields = r#"<pivotFields><pivotField axis="axisRow" showAll="0"/><pivotField axis="axisCol" showAll="0"/><pivotField dataField="1" showAll="0"/></pivotFields><rowFields><field x="0"/></rowFields><rowItems><i/></rowItems><colFields><field x="1"/></colFields><colItems><i/></colItems>"#;
    let place = r#"ref="B3:D6" firstHeaderRow="1" firstDataRow="2" firstDataCol="1""#;
    let styles = format!(
        r#"<styleSheet {MAIN}><fonts><font/></fonts><fills><fill/><fill/><fill><patternFill patternType="solid"><fgColor rgb="FFFFCC00"/></patternFill></fill></fills><borders><border/></borders><cellXfs><xf/><xf fillId="2" applyFill="1"/></cellXfs></styleSheet>"#
    );
    let blanks = r#"<c r="D3" s="1"/><c r="E3" s="1"/><c r="F3" s="1"/></row><row r="4">"#;
    let file = grids(&RIDES, (3, 2), &across)
        .pivot("P", RANGE, FIELDS, place, &format!("{fields}{SUM}"))
        .linked(BOOK, "look", "styles", "xl/styles.xml", &styles)
        .change("xl/worksheets/sheet2.xml", r#"</row><row r="4">"#, blanks);
    let (files, notes) = file.read();
    assert!(files.contains_key("pivots/p.json"), "{notes}");
    assert!(line(&files, "sums", "E3").contains("E3:F3"), "{}", files["sheets/sums.cells"]);
}

#[test]
fn a_pivot_table_that_cannot_be_read_is_said() {
    let place = r#"ref="B3:C6" firstHeaderRow="1" firstDataRow="1" firstDataCol="1""#;
    let inside = format!("{TOWNS}{SUM}");
    let file = grids(&RIDES, (3, 2), &SHOWN).pivot("P", RANGE, FIELDS, place, &inside).pivot(
        "Broken",
        RANGE,
        FIELDS,
        r#"ref="?""#,
        &inside,
    );
    let (files, notes) = file.read();
    assert!(files.contains_key("pivots/p.json"), "{notes}");
    assert!(notes.contains("Broken (it cannot be read)"), "{notes}");
}

#[test]
fn a_filter_on_a_number_follows_its_cell() {
    let shown: [&[&str]; 5] = [
        &["Rides", "5"],
        &[],
        &["Row Labels", "Sum of Rides"],
        &["Pier", "5"],
        &["Grand Total", "5"],
    ];
    let place = r#"ref="B3:C5" firstHeaderRow="1" firstDataRow="1" firstDataCol="1""#;
    let fields = FIELDS.replace(
        r#"name="Rides"><sharedItems/>"#,
        r#"name="Rides"><sharedItems><n v="4"/><n v="5"/></sharedItems>"#,
    );
    let inside = TOWNS.replace(
        r#"dataField="1" showAll="0"/>"#,
        r#"axis="axisPage" dataField="1" showAll="0"><items><item x="0"/><item x="1"/></items></pivotField>"#,
    );
    let inside = format!(r#"{inside}<pageFields><pageField fld="2" item="1"/></pageFields>{SUM}"#);
    let file = grids(&RIDES, (1, 2), &shown).pivot("P", RANGE, &fields, place, &inside);
    let (files, notes) = file.read();
    let expected = serde_json::json!([
        { "column": "Rides", "op": "equal", "value": { "ref": "Sums!C1" } },
    ]);
    assert_eq!(json(&files, "pivots/p.json")["filters"], expected, "{notes}");
}

#[test]
fn a_pivot_table_that_would_show_something_else_stays_as_it_is() {
    let place = r#"ref="B3:C6" firstHeaderRow="1" firstDataRow="1" firstDataCol="1""#;
    let inside = format!("{TOWNS}{SUM}");
    let stays = |file: Xlsx, why: &str| {
        let (files, notes) = file.read();
        assert!(notes.contains(why), "{why}: {notes}");
        assert!(!files.keys().any(|name| name.starts_with("pivots/")), "{why}");
        assert!(!files.keys().any(|name| name.starts_with("tables/")), "{why}");
        assert!(line(&files, "sums", "C6").contains("12"), "{why}");
    };
    let with = |from: &str, fields: &str, inside: &str| {
        grids(&RIDES, (3, 2), &SHOWN).pivot("P", from, fields, place, inside)
    };
    let swap = |from: &str, to: &str| {
        assert!(inside.contains(from));
        with(RANGE, FIELDS, &inside.replace(from, to))
    };

    // The data changed since the last refresh.
    let mut rides = RIDES;
    rides[1] = &["Pier", "Cargo", "40"];
    let changed = grids(&rides, (3, 2), &SHOWN).pivot("P", RANGE, FIELDS, place, &inside);
    stays(changed, "something else than its data gives now");
    // It feeds itself, through a formula in its data.
    rides[1] = &["Pier", "Cargo", "=Sums!C6/3|4"];
    let circle = grids(&rides, (3, 2), &SHOWN).pivot("P", RANGE, FIELDS, place, &inside);
    stays(circle, "depends on what it shows");
    rides[1] = &["Pier", "Cargo", "=RAND()*0+4|4"];
    let restless = grids(&rides, (3, 2), &SHOWN).pivot("P", RANGE, FIELDS, place, &inside);
    stays(restless, "each time it is calculated");

    rides[1] = &["Pier", "Cargo", "=TODAY()*0+4|4"];
    let daily = grids(&rides, (3, 2), &SHOWN).pivot("P", RANGE, FIELDS, place, &inside);
    stays(daily, "or every day");
    let clock =
        r#"</sheets><definedNames><definedName name="Stamp">NOW()</definedName></definedNames>"#;
    rides[1] = &["Pier", "Cargo", "=Stamp*0+4|4"];
    let named = grids(&rides, (3, 2), &SHOWN).pivot("P", RANGE, FIELDS, place, &inside);
    stays(named.change(BOOK, "</sheets>", clock), "each time it is calculated");
    // More towns would fill what its data reads.
    rides[1] = &["Pier", "Cargo", "=SUM(Sums!C10:C20)+4|4"];
    let below = grids(&rides, (3, 2), &SHOWN).pivot("P", RANGE, FIELDS, place, &inside);
    stays(below, "the cells it may grow into");
    // A pivot has another word for the total, which a lookup would miss.
    let mut sums = SHOWN;
    sums[0] = &["Row Labels", "Sum of Rides", "", "=VLOOKUP(\"Grand Total\",B4:C6,2,FALSE)|12"];
    let lookup = grids(&RIDES, (3, 2), &sums).pivot("P", RANGE, FIELDS, place, &inside);
    stays(lookup, "formulas or rules read its labels");
    // Nor would a rule that looks for it, or a lookup of a number among the headers, find it.
    let rule = r#"</sheetData><conditionalFormatting sqref="B3:C6"><cfRule type="expression" dxfId="0" priority="1"><formula>$B3="Grand Total"</formula></cfRule></conditionalFormatting>"#;
    let ruled = with(RANGE, FIELDS, &inside)
        .linked(
            BOOK,
            "look",
            "styles",
            "xl/styles.xml",
            &format!(
                r#"<styleSheet {MAIN}><dxfs><dxf><font><b/></font></dxf></dxfs></styleSheet>"#
            ),
        )
        .change("xl/worksheets/sheet2.xml", "</sheetData>", rule);
    stays(ruled, "formulas or rules read its labels");
    let hidden = inside.replace(
        r#"<pivotField showAll="0"/>"#,
        r#"<pivotField showAll="0"><items><item h="1" x="0"/><item x="1"/></items></pivotField>"#,
    );
    stays(with(RANGE, FIELDS, &hidden), "as a slicer does");
    stays(swap(r#"axis="axisRow""#, r#"axis="axisRow" autoShow="1""#), "first or last groups");
    let list = r#"</sheetData><dataValidations><dataValidation type="list" sqref="H1"><formula1>INDIRECT("B4:B6")</formula1></dataValidation></dataValidations>"#;
    let listed = with(RANGE, FIELDS, &inside);
    stays(listed.change("xl/worksheets/sheet2.xml", "</sheetData>", list), "formulas or rules");
    // Nor does a formula find another header by its old text, whether it is in the formula or beside it.
    let asks =
        ["=MATCH(\"Row Labels\",B1:B4,0)|3", "=MATCH(\"Row*\",B1:B4,0)|3", "=MATCH(E6,B1:B4,0)|3"];
    for own in asks.map(|formula| ["Grand Total", "12", "", "Row Labels", formula]) {
        let sums: [&[&str]; 4] = [SHOWN[0], SHOWN[1], SHOWN[2], &own];
        let named = grids(&RIDES, (3, 2), &sums).pivot("P", RANGE, FIELDS, place, &inside);
        stays(named, "formulas or rules read its labels");
    }
    sums[0] = SHOWN[0];
    sums[3] = &["Grand Total", "12", "=SUM(INDIRECT(\"A1\"))|0"];
    let open = grids(&RIDES, (3, 2), &sums).pivot("P", RANGE, FIELDS, place, &inside);
    stays(open, "as INDIRECT does");
    let sorted = r#"showAll="0" outline="0" defaultSubtotal="0" sortType="descending"><items>"#;
    let sorted = inside.replacen(r#"showAll="0"><items>"#, sorted, 1);
    let two = sorted.replace(r#"<field x="0"/>"#, r#"<field x="0"/><field x="1"/>"#);
    stays(with(RANGE, FIELDS, &two), "from last to first");
    // The rows of a formula cannot be in a table.
    let array = with(RANGE, FIELDS, &inside).change(
        SHEET,
        r#"<c r="C2"><v>4</v>"#,
        r#"<c r="C2"><f t="array" ref="C2:C3">{4;3}</f><v>4</v>"#,
    );
    stays(array, "fills several cells");

    let elsewhere = RANGE.replace("/>", r#" r:id="x"/>"#);
    stays(with(&elsewhere, FIELDS, &inside), "not in the file's own cells");
    stays(with(RANGE, &FIELDS.replace("Rides", "Trips"), &inside), "columns of its data");
    let formula =
        FIELDS.replace(r#"name="Rides""#, r#"name="Rides" formula="1" databaseField="0""#);
    stays(with(RANGE, &formula, &inside), "Excel works out itself");
    stays(swap(r#"fld="2""#, r#"fld="2" subtotal="stdDev""#), "a sum, a count or an average");
    stays(swap(r#"fld="2""#, r#"fld="2" showDataAs="runTotal""#), "in relation to others");
    stays(swap(r#"<field x="0"/>"#, r#"<field x="0"/><field x="1"/>"#), "outline");
    stays(swap("<dataFields>", "<filters><filter/></filters><dataFields>"), "filters its groups");
    stays(swap(SUM, ""), "no values");
}

#[test]
fn what_reads_a_pivot_follows_its_data_in_the_check() {
    let place = r#"ref="B3:C6" firstHeaderRow="1" firstDataRow="1" firstDataCol="1""#;
    let mut rides = RIDES;
    // The file has another value than the formula gives.
    rides[1] = &["Pier", "Cargo", "=2+3|4"];
    let sums: [&[&str]; 4] = [SHOWN[0], SHOWN[1], SHOWN[2], &["Grand Total", "12", "=C5*2|18"]];
    let file =
        grids(&rides, (3, 2), &sums).pivot("P", RANGE, FIELDS, place, &format!("{TOWNS}{SUM}"));
    let import = support::import(&file.bytes()).unwrap().with_pivots();
    let live = support::open(&support::files(&import.book));
    let found = support::compare(&import, &live).different;
    let found: Vec<_> = found.iter().map(|one| (one.at.cell.to_string(), one.follows)).collect();
    assert_eq!(found, [("C2".to_string(), false), ("D6".to_string(), true)]);
}

/// `Rides` as a table, whose menus have chosen something, with some of its rows hidden.
fn filtered(columns: &str, hidden: &[u32]) -> Xlsx {
    let mut cells = cells_from((1, 1), &RIDES);
    for row in hidden {
        cells = cells
            .replace(&format!(r#"<row r="{row}">"#), &format!(r#"<row r="{row}" hidden="1">"#));
    }
    let table = format!(
        r#"<table {MAIN} id="1" name="Log" displayName="Log" ref="A1:C5"><autoFilter ref="A1:C5">{columns}</autoFilter><tableColumns><tableColumn id="1" name="Town"/><tableColumn id="2" name="Bike"/><tableColumn id="3" name="Rides"/></tableColumns></table>"#
    );
    Xlsx::new(&[("Rides", &cells)]).linked(SHEET, "t", "table", "xl/tables/table1.xml", &table)
}

#[test]
fn the_filters_of_a_table_come_along() {
    let town = r#"<filterColumn colId="0"><filters><filter val="pier"/><filter val="Harbor"/></filters></filterColumn>"#;
    let rides = r#"<filterColumn colId="2"><customFilters><customFilter operator="greaterThan" val="4"/></customFilters></filterColumn>"#;
    let (files, notes) = filtered(&format!("{town}{rides}"), &[2, 3, 5]).read();
    let expected = serde_json::json!([
        { "column": "Town", "op": "equal", "value": ["Pier", "Harbor"] },
        { "column": "Rides", "op": "greater", "value": 4 },
    ]);
    assert_eq!(json(&files, "tables/log.json")["filters"], expected, "{notes}");
    let rows = serde_json::json!([
        { "range": "2:3", "filtered": true }, { "range": "5", "filtered": true },
    ]);
    assert_eq!(json(&files, "sheets/rides.json")["rows"], rows);
    assert!(!notes.contains("filters"), "{notes}");

    // A text that no row has now stays the text it is.
    let gone = r#"<filterColumn colId="0"><filters><filter val="Pier"/><filter val="007"/><filter val="Size?"/></filters></filterColumn>"#;
    let (files, _) = filtered(gone, &[3, 5]).read();
    let value = &json(&files, "tables/log.json")["filters"][0]["value"];
    assert_eq!(*value, serde_json::json!(["Pier", "007", "Size?"]));

    // Those that hide other rows, or that there are none of here, stay out and are named.
    let top = r#"<filterColumn colId="2"><top10 val="2"/></filterColumn>"#;
    let shown = r#"<filterColumn colId="2"><filters><filter val="4"/><filter val="5"/><filter val="1,500"/></filters></filterColumn>"#;
    let starts = r#"<filterColumn colId="0"><customFilters><customFilter val="P*"/></customFilters></filterColumn>"#;
    for (columns, hidden) in
        [(town, &[2, 3][..]), (top, &[3, 5]), (shown, &[3, 5]), (starts, &[3, 5])]
    {
        let (files, notes) = filtered(columns, hidden).read();
        assert!(json(&files, "tables/log.json")["filters"].is_null(), "{columns}");
        assert_eq!(json(&files, "sheets/rides.json")["rows"][0]["hidden"], true);
        assert!(notes.contains("Left out the filters on Rides"), "{notes}");
    }
}

#[test]
fn a_filter_on_days_comes_along() {
    let days = |days: [&str; 4]| {
        let rows = days.map(|day| [day, "1"]);
        let mut all: Vec<&[&str]> = vec![&["Day", "Rides"]];
        all.extend(rows.iter().map(|row| &row[..]));
        let mut cells = cells_from((1, 1), &all);
        for row in 2..=5 {
            cells = cells.replace(&format!(r#"r="A{row}""#), &format!(r#"r="A{row}" s="1""#));
        }
        cells
    };
    // The last days of April, and the first of May.
    let cells = days(["46141", "46142", "46143", "46144"]);
    let styles = format!(
        r#"<styleSheet {MAIN}><fonts><font/></fonts><fills><fill/></fills><borders><border/></borders><cellXfs><xf/><xf numFmtId="14" applyNumberFormat="1"/></cellXfs></styleSheet>"#
    );
    let file_of = |cells: &str, filter: &str| {
        let cells = cells.replace(r#"<row r="4">"#, r#"<row r="4" hidden="1">"#);
        let cells = cells.replace(r#"<row r="5">"#, r#"<row r="5" hidden="1">"#);
        let table = format!(
            r#"<table {MAIN} id="1" name="Log" displayName="Log" ref="A1:B5"><autoFilter ref="A1:B5"><filterColumn colId="0">{filter}</filterColumn></autoFilter><tableColumns><tableColumn id="1" name="Day"/><tableColumn id="2" name="Rides"/></tableColumns></table>"#
        );
        Xlsx::new(&[("Rides", &cells)])
            .linked(SHEET, "t", "table", "xl/tables/table1.xml", &table)
            .linked(BOOK, "look", "styles", "xl/styles.xml", &styles)
    };
    let file = |filter: &str| {
        let (files, notes) = file_of(&cells, filter).read();
        let own = json(&files, "tables/log.json")["filters"][0].clone();
        assert!(!own.is_null(), "{notes}");
        own
    };
    let day = |day: &str| serde_json::json!({ "date": day });
    let month =
        r#"<filters><dateGroupItem year="2026" month="4" dateTimeGrouping="month"/></filters>"#;
    let own = file(month);
    assert_eq!((&own["value"], &own["to"]), (&day("2026-04-01"), &day("2026-04-30")));
    let two = r#"<filters><dateGroupItem year="2026" month="4" day="29" dateTimeGrouping="day"/><dateGroupItem year="2026" month="4" day="30" dateTimeGrouping="day"/></filters>"#;
    assert_eq!(file(two)["value"], serde_json::json!([day("2026-04-29"), day("2026-04-30")]));
    let between = r#"<customFilters and="1"><customFilter operator="greaterThanOrEqual" val="46141"/><customFilter operator="lessThan" val="46143"/></customFilters>"#;
    let own = file(between);
    assert_eq!((&own["op"], &own["to"]), (&"between".into(), &day("2026-04-30")));
    // The same days in a file that counts from 1904.
    let early = cells.replace("46141", "44679").replace("46142", "44680");
    let early = early.replace("46143", "44681").replace("46144", "44682");
    let early = file_of(&early, &between.replace("46141", "44679").replace("46143", "44681"));
    let early = early.change(BOOK, "<workbookPr/>", r#"<workbookPr date1904="1"/>"#);
    let own = json(&early.read().0, "tables/log.json")["filters"][0].clone();
    assert_eq!((&own["value"], &own["to"]), (&day("2026-04-29"), &day("2026-04-30")));
}

#[test]
fn sparklines_come_as_formulas_and_what_differs_is_said() {
    let one = |f: &str, at: &str| {
        format!("<x14:sparkline><xm:f>{f}</xm:f><xm:sqref>{at}</xm:sqref></x14:sparkline>")
    };
    let group = |attrs: &str, all: &[String]| {
        format!(
            r#"<x14:sparklineGroup {attrs}><x14:colorSeries rgb="FF376092"/><x14:colorLow theme="5"/><x14:sparklines>{}</x14:sparklines></x14:sparklineGroup>"#,
            all.concat()
        )
    };
    let shared = r#"type="column" displayEmptyCellsAs="gap" low="1" minAxisType="group" maxAxisType="group""#;
    let groups = [
        group(shared, &[one("Plan!A1:C1", "D1"), one("Plan!A2:C2", "D2")]),
        group(r#"dateAxis="1""#, &[one("Plan!A1:A2", "A3")]),
        group("", &[one("Plan!A1:B1", "C1"), one("Plan!A1:C2", "E1"), one("Plan!#REF!", "E2")]),
        "<x14:sparklineGroup><x14:sparklines><x14:sparkline><xm:sqref>E3</xm:sqref></x14:sparkline>\
         </x14:sparklines></x14:sparklineGroup>"
            .to_string(),
        group(r#"maxAxisType="group""#, &[one("Plan!A1:B1", "F1"), one("Plan!A3:B3", "F3")]),
    ];
    let row = |n: u32| {
        let cell = |col: &str| format!(r#"<c r="{col}{n}"><v>{n}</v></c>"#);
        format!(r#"<row r="{n}">{}</row>"#, ["A", "B", "C"].map(cell).concat())
    };
    let sheet = format!(
        r#"<sheetData>{}{}</sheetData><extLst><ext xmlns:x14="x14" uri="{{05C60535-1F16-4fd2-B633-F4F36F0B64E0}}"><x14:sparklineGroups xmlns:xm="xm">{}</x14:sparklineGroups></ext></extLst>"#,
        row(1),
        row(2),
        groups.concat()
    );
    let (files, notes) = Xlsx::new(&[("Plan", &sheet)]).read();
    let first = line(&files, "plan", "D1");
    assert!(
        first.starts_with(r##"=SPARKLINE(A1:C1,{"charttype","column";"color","#376092";"##),
        "{first}"
    );
    assert!(first.ends_with("},$A$1:$C$2) fill:D1:D2"), "{first}");
    assert!(line(&files, "plan", "A3").contains(r#""empty","zero""#));
    assert_eq!(line(&files, "plan", "C1"), "1");
    for said in [
        "behind a value are left out: Plan!C1",
        "their dates",
        "draw no cells: Plan!E3",
        "cannot be compared: from Plan!F1 on",
    ] {
        assert!(notes.contains(said), "{said}\n{notes}");
    }
}
