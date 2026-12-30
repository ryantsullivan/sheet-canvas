//! What a person did to an exported file is found again, and nothing else is.

mod support;

use std::path::Path;

use serde_json::json;
use sheet_import::{Edits, Exported, Import, edits, put_in, suggest};
use sheet_kit::SheetKit;
use sheet_live::page::Axis;
use sheet_live::suggest::{Pick, Stamp, Why};
use sheet_live::{Draft, Refused, Session};
use sheet_model::cells::{CellLine, Content};
use sheet_model::files::{Author, AuthorKind, DefinedName};
use sheet_model::{CellPos, CellValue, Role};
use sheet_trace::Model;
use yrs::{Doc, Transact};

fn export(live: &Session) -> Import {
    let kit = SheetKit::neutral();
    let model = Model::with_results(live.book(), &kit, live.results(), |at| live.value_at(at));
    let book = sheet_export::workbook(&model, true, &live.cases()).book;
    support::import(&sheet_export::write_xlsx(&book).unwrap()).unwrap()
}

/// What is found after a workbook was changed as a person would in Excel.
fn after(
    files: &sheet_live::Files,
    change: impl FnOnce(&mut Draft) -> Result<(), Refused>,
) -> Edits {
    let (doc, mut live) = opened(files);
    let was = export(&live);
    edit(&doc, &mut live, change);
    edits(&was, &export(&live), &SheetKit::neutral()).unwrap()
}

fn example(name: &str) -> sheet_live::Files {
    let mut out = sheet_live::Files::default();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples").join(name);
    let mut folders = vec![root.clone()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            let name = path.strip_prefix(&root).unwrap().display().to_string();
            let text = std::fs::read_to_string(&path).unwrap();
            if let Some(id) = name.strip_prefix("sheets/").and_then(|n| n.strip_suffix(".cells")) {
                out.sheets.insert(id.into(), sheet_model::cells::SheetCells::read(&text).0);
            } else if name == "workbook.json" {
                out.book = serde_json::from_str(&text).unwrap();
            } else if !name.starts_with("publish/") {
                out.parts.insert(name, serde_json::from_str(&text).unwrap());
            }
        }
    }
    out
}

fn at(text: &str) -> CellPos {
    text.parse().unwrap()
}

fn put(draft: &mut Draft, sheet: &str, cell: &str, content: Content) {
    let sheet = draft.sheet(sheet).unwrap();
    let mut line = sheet.at(at(cell)).unwrap_or_else(|| CellLine::new(Content::Blank));
    line.content = content;
    sheet.put(at(cell), Some(line));
}

fn formula(text: &str) -> Content {
    Content::Formula(format!("={text}"))
}

fn marked(text: &str) -> Content {
    Content::Text(sheet_model::Words::from_markdown(text).unwrap())
}

#[test]
fn words_with_a_look_go_to_excel_and_come_back() {
    let mut files = example("bike-share.sheet");
    let texts = [
        ("**Late**, *soon* or ~~never~~ <u>x</u>", None, Some("bold")),
        ("[red]{danger} [own]{#7030a0} and [plan](#Plan!B4)", None, None),
        ("see **[the menu](https://tea.example/a_(b))**", Some(Role::Label), None),
        ("*all* **[of]{danger}** it\nnew line  ", Some(Role::Label), Some("wrap")),
        ("**whole**", None, None),
    ];
    let id = files.sheets.keys().next().unwrap().clone();
    for (row, (text, role, _)) in (200..).zip(&texts) {
        let line = CellLine { role: *role, ..CellLine::new(marked(text)) };
        files.sheets.get_mut(&id).unwrap().cells.insert(CellPos::new(row, 1), line);
    }
    let (_, live) = opened(&files);
    let back = export(&live);
    let cells = &back.book.sheets[&id].cells.cells;
    for (row, (text, ..)) in (200..).zip(&texts).take(4) {
        let found = &cells[&CellPos::new(row, 1)];
        assert_eq!(found.content, marked(text), "{found:?}");
        assert_eq!(found.link, None);
    }
    // What all of the words have in common is the cell's.
    let whole = &cells[&CellPos::new(204, 1)];
    assert_eq!(whole.content, Content::Text("whole".into()));
    assert!(whole.style.is_some() || whole.role == Some(Role::Header));
    assert!(!back.notes.iter().any(|note| note.contains("one size")), "{:?}", back.notes);
}

#[test]
fn a_look_that_words_got_in_excel_is_suggested() {
    let mut files = example("bike-share.sheet");
    let id = files.sheets.keys().next().unwrap().clone();
    let two = "[a](https://a.example), [b](https://b.example) and c";
    for (row, text) in [(200, "due soon"), (201, two)] {
        let line = CellLine::new(marked(text));
        files.sheets.get_mut(&id).unwrap().cells.insert(CellPos::new(row, 1), line);
    }
    let found = after(&files, |_| Ok(()));
    assert!(found.is_empty(), "{:?}", found.cells);
    let found = after(&files, |draft| {
        put(draft, &id, "A200", marked("due **soon**"));
        put(draft, &id, "A201", marked(&two.replace(" and c", " and **d**")));
        Ok(())
    });
    let edits = found.cells.values().next().unwrap();
    assert_eq!(edits.len(), 2, "{edits:?}");
    assert_eq!(edits[&at("A200")].content, Some(marked("due **soon**")));
    // Excel has no place for the two links, and they are not lost here for it.
    let (live, _) = accepted(&files, |draft| {
        put(draft, &id, "A201", marked(&two.replace(" and c", " and **d**")));
        Ok(())
    });
    let line = &live.files().sheets[&id].cells[&at("A201")];
    assert_eq!(line.content, marked(&two.replace(" and c", " and **d**")));
    // The same for the words of a cell with a link of its own, and for two pieces with one address.
    for (text, link) in [
        ("see [menu](https://b.example) now", Some("https://a.example".to_string())),
        ("[a](https://a.example) or [b](https://a.example) now", None),
    ] {
        let mut files = files.clone();
        let line = CellLine { link: link.clone(), ..CellLine::new(marked(text)) };
        files.sheets.get_mut(&id).unwrap().cells.insert(CellPos::new(202, 1), line);
        let (live, _) = accepted(&files, |draft| {
            let sheet = draft.sheet(&id).unwrap();
            let line = sheet.at(at("A202")).unwrap();
            let content = marked(&text.replace("now", "later"));
            sheet.put(at("A202"), Some(CellLine { content, ..line }));
            Ok(())
        });
        let line = &live.files().sheets[&id].cells[&at("A202")];
        assert_eq!(line.content, marked(&text.replace("now", "later")));
        assert_eq!(line.link, link);
    }
}

/// The cells that got other content, as `Sheet!A1 =…`.
fn contents(edits: &Edits) -> Vec<String> {
    let mut out = Vec::new();
    for (sheet, cells) in &edits.cells {
        for (at, edit) in cells {
            if let Some(content) = &edit.content {
                out.push(format!("{sheet}!{}", CellLine::new(content.clone()).text(*at)));
            }
        }
    }
    out
}

#[test]
fn a_file_that_nobody_changed_has_no_edits() {
    for name in ["harbour-kayaks.sheet", "bike-share.sheet"] {
        let found = after(&example(name), |_| Ok(()));
        assert!(found.is_empty(), "{name}: {:?}", found.cells);
        assert_eq!(found.notes, Vec::<String>::new(), "{name}");
        assert!(found.added.is_empty() && found.remarks.is_empty());
    }
}

#[test]
fn links_that_changed_are_told() {
    let found = after(&example("bike-share.sheet"), |draft| {
        let line = CellLine {
            link: Some("https://rides.example/new".into()),
            ..CellLine::new(Content::Text("Fare table".into()))
        };
        draft.sheet("inputs").unwrap().put(at("C5"), Some(line));
        Ok(())
    });
    let said = "Links changed in Excel on Inputs, which is not suggested.";
    assert!(found.notes.iter().any(|note| note == said), "{:?}", found.notes);
}

#[test]
fn what_a_pivot_table_shows_is_no_edit() {
    let mut files = example("harbour-kayaks.sheet");
    let pivot = json!({ "version": 1, "name": "ByRegion", "source": "Trips", "at": "Trips!J3",
        "rows": [{ "column": "Region" }], "values": [{ "column": "Revenue", "as": "sum" }] });
    files.parts.insert("pivots/by-region.json".into(), pivot);
    let across = json!({ "version": 1, "name": "Across", "source": "Trips", "at": "Trips!M3",
        "rows": [{ "column": "Month" }], "columns": [{ "column": "Region" }],
        "values": [{ "column": "Revenue", "as": "sum" }] });
    files.parts.insert("pivots/across.json".into(), across);
    let was = export(&opened(&files).1);
    assert_eq!(was.pivots["trips"].len(), 2);
    // A new region is one more row in the one and one more column in the other, once Excel refreshed them.
    let found = after(&files, |draft| {
        put(draft, "trips", "B2", Content::Text("Zenith".into()));
        Ok(())
    });
    assert_eq!(contents(&found), ["Trips!B2   \"Zenith\""]);
    assert!(found.added.is_empty() && found.notes.is_empty(), "{:?}", found.notes);

    // One more group at the end of the sheet, above the same total, is no new row beside other edits.
    let mut files = example("harbour-kayaks.sheet");
    let low = json!({ "version": 1, "name": "Low", "source": "Trips", "at": "Trips!J33",
        "rows": [{ "column": "Region" }], "totals": true,
        "values": [{ "column": "Revenue", "as": "sum" }] });
    files.parts.insert("pivots/low.json".into(), low);
    let found = after(&files, |draft| {
        put(draft, "trips", "B2", Content::Text("Zenith".into()));
        put(draft, "trips", "C37", Content::Number(12.0));
        Ok(())
    });
    assert_eq!(contents(&found), ["Trips!B2   \"Zenith\"", "Trips!C37  12"]);
    assert!(found.added.is_empty() && found.notes.is_empty(), "{:?}", found.notes);

    // What a person makes themselves counts, a PivotTable too.
    let (doc, mut live) = opened(&files);
    let was = export(&live);
    edit(&doc, &mut live, |draft| {
        put(draft, "trips", "B2", Content::Text("Zenith".into()));
        Ok(())
    });
    let mut now = export(&live);
    now.pivots.get_mut("trips").unwrap()[0].0 = "Mine".into();
    let found = edits(&was, &now, &SheetKit::neutral()).unwrap();
    assert!(contents(&found).iter().any(|cell| cell.contains("J37")), "{:?}", contents(&found));
    assert!(
        found.notes.iter().any(|note| note.contains("The PivotTable Mine")),
        "{:?}",
        found.notes
    );
}

#[test]
fn numbers_formulas_and_looks_are_found() {
    let found = after(&example("harbour-kayaks.sheet"), |draft| {
        put(draft, "trips", "D2", Content::Number(4700.0));
        put(draft, "dashboard", "B10", formula("B7-B9*1.1"));
        put(draft, "dashboard", "D1", Content::Text("Asked for".into()));
        let mut line = draft.sheet("dashboard").unwrap().at(at("C11")).unwrap();
        line.format = Some("percent0".into());
        draft.part("styles.json").insert("styles".into(), json!({ "loud": { "bold": true } }));
        line.style = Some("loud".into());
        draft.sheet("dashboard").unwrap().put(at("C11"), Some(line));
        Ok(())
    });
    assert_eq!(
        contents(&found),
        ["Dashboard!D1   \"Asked for\"", "Dashboard!B10  =B7-B9*1.1", "Trips!D2   4700"]
    );
    let look = &found.cells["Dashboard"][&at("C11")];
    assert_eq!((look.format.as_deref(), &look.look["bold"]), (Some("0%"), &json!(true)));
    assert_eq!(found.notes, Vec::<String>::new());
}

#[test]
fn rows_in_the_middle_are_told_apart_from_the_edits_around_them() {
    let found = after(&example("harbour-kayaks.sheet"), |draft| {
        draft.insert_lines("dashboard", Axis::Row, 8, 2)?;
        put(draft, "dashboard", "A8", Content::Text("Extra".into()));
        put(draft, "dashboard", "B8", Content::Number(12.0));
        put(draft, "dashboard", "A9", Content::Text("More".into()));
        // The rows from 8 on are two further down now. One reads what was added, one does not.
        put(draft, "dashboard", "B12", formula("B7-B11-1"));
        put(draft, "dashboard", "D12", formula("B8*2"));
        Ok(())
    });
    assert_eq!(found.notes.len(), 1, "{:?}", found.notes);
    assert_eq!(contents(&found), ["Dashboard!B10  =B7-B9-1"]);
    let added = &found.added[0];
    assert_eq!((added.lines.as_str(), added.before.as_str()), ("8:9", "8"));
    assert_eq!(added.cells.len(), 3);
    assert!(found.notes.iter().any(|note| note.contains("Dashboard!D10")), "{:?}", found.notes);
}

#[test]
fn removed_rows_are_told_and_what_follows_is_no_edit() {
    let found = after(&example("harbour-kayaks.sheet"), |draft| {
        draft.remove_lines("dashboard", Axis::Row, 12, 12)?;
        put(draft, "dashboard", "A12", Content::Text("In short".into()));
        Ok(())
    });
    assert_eq!(contents(&found), ["Dashboard!A13  \"In short\""]);
    assert!(found.notes.iter().any(|note| note.starts_with("Row 12 of Dashboard was removed")));
}

#[test]
fn a_new_sheet_and_a_new_name_come_along() {
    let found = after(&example("harbour-kayaks.sheet"), |draft| {
        let id = draft.add_sheet("Notes")?;
        draft.insert_lines("dashboard", Axis::Row, 3, 1)?;
        put(draft, "dashboard", "A3", Content::Text("Between".into()));
        put(draft, &id, "A1", formula("Dashboard!B8*2"));
        let name = json!({ "name": "Goal", "ref": "Dashboard!$C$12" });
        draft.book.entry("names").or_insert_with(|| json!([])).as_array_mut().unwrap().push(name);
        Ok(())
    });
    let sheet = &found.sheets[0];
    assert_eq!(sheet.name, "Notes");
    // Both as if the row had never been added.
    assert_eq!(sheet.cells.at(at("A1")).unwrap().content, formula("Dashboard!B7*2"));
    assert_eq!(found.notes, Vec::<String>::new());
    let goal = found.names.iter().find(|name| name.name == "Goal").unwrap();
    assert!(goal.refers_to.ends_with("Dashboard!$C$11"), "{}", goal.refers_to);
}

#[test]
fn a_name_that_leads_to_no_sheet_is_not_suggested() {
    let (_, live) = opened(&example("bike-share.sheet"));
    let now = repacked(&live, |name, text| {
        let lost = "<definedNames><definedName name=\"Lost\">'Not there'!$C$12</definedName>";
        Some(if name == "xl/workbook.xml" {
            text.replacen("<definedNames>", lost, 1)
        } else {
            text
        })
    });
    assert!(now.book.workbook.names.iter().any(|name| name.name == "Lost"));
    let found = edits(&export(&live), &now, &SheetKit::neutral()).unwrap();
    assert!(found.names.is_empty(), "{:?}", found.names);
    assert!(found.notes.iter().any(|note| note.contains("Lost")), "{:?}", found.notes);
}

/// The workbook as a session, with the document it lives in.
fn opened(files: &sheet_live::Files) -> (Doc, Session) {
    let doc = Doc::new();
    let changes = sheet_live::Wire::changes(&Default::default(), &files.wire());
    sheet_live::wire::write(&mut doc.transact_mut(), &changes);
    let engine = Box::new(sheet_calc::Engine::new());
    let mut live = Session::new("t", SheetKit::neutral(), engine);
    live.sync(&doc);
    (doc, live)
}

fn edit(doc: &Doc, live: &mut Session, change: impl FnOnce(&mut Draft) -> Result<(), Refused>) {
    let version = live.version();
    live.edit(&mut doc.transact_mut(), &version, |_| Ok(vec![]), change).unwrap();
}

#[test]
fn edits_become_a_suggestion_that_follows_what_changed_here_since() {
    let files = example("harbour-kayaks.sheet");
    let (_, before) = opened(&files);
    let was = export(&before);
    // The export is read back from its record.
    let exported = Exported::new("plans/kayaks.sheet", &before);
    let kept = Exported::from_json(exported.to_json()).unwrap();
    assert!(kept.files.wire() == exported.files.wire() && kept.blocks == exported.blocks);

    let (excel_doc, mut excel) = opened(&files);
    edit(&excel_doc, &mut excel, |draft| {
        put(draft, "dashboard", "C11", Content::Number(0.5));
        put(draft, "dashboard", "B10", formula("B7-B9*1.1"));
        put(draft, "dashboard", "A1", Content::Text("Place".into()));
        put(draft, "dashboard", "D1", formula("Notes!A1"));
        put(draft, "trips", "D2", Content::Number(4700.0));
        let id = draft.add_sheet("Notes")?;
        let mut line = CellLine::new(Content::Number(0.25));
        line.format = Some("percent1".into());
        draft.sheet(&id).unwrap().put(at("A1"), Some(line));
        Ok(())
    });
    let now = export(&excel);
    let kit = SheetKit::neutral();
    let found = edits(&was, &now, &kit).unwrap();

    // Meanwhile a row came in here, one of the cells changed, and one got the same edit.
    let (doc, mut live) = opened(&files);
    edit(&doc, &mut live, |draft| {
        draft.insert_lines("dashboard", Axis::Row, 5, 1)?;
        put(draft, "dashboard", "A1", Content::Text("Area".into()));
        put(draft, "trips", "D2", Content::Number(4700.0));
        Ok(())
    });
    let person =
        Author { kind: AuthorKind::Person, name: "Robin".into(), other: Default::default() };
    let stamp = Stamp { author: person, now: support::NOW.into(), seed: 7 };
    let why = Why { reason: "Changed in Excel".into(), batch: None };
    let mut notes = Vec::new();
    let made = suggest((&kept, &was), &found, &live, (&why, &stamp), &mut notes).unwrap().unwrap();
    assert_eq!(notes, Vec::<String>::new());
    assert!(put_in(&mut live, &mut doc.transact_mut(), &made).unwrap());

    let open = live.suggestions();
    let fits = &open[0].changes;
    let stale = fits.iter().filter(|fit| fit.stale.is_some());
    let stale: Vec<String> = stale.map(|fit| fit.change.place(&live)).collect();
    assert_eq!(stale, ["Dashboard!A1"]);
    let places: Vec<String> = fits.iter().map(|fit| fit.change.place(&live)).collect();
    assert!(!places.iter().any(|place| place.starts_with("Trips")), "{places:?}");

    let picks = [Pick::all(made.id)];
    live.settle(&mut doc.transact_mut(), &picks, true).unwrap();
    let cell = |sheet: &str, cell: &str| live.cells(sheet)[&at(cell)].clone();
    assert_eq!(cell("dashboard", "C12").content, Content::Number(0.5));
    assert_eq!(cell("dashboard", "B11").content, formula("B8-B10*1.1"));
    assert_eq!(cell("dashboard", "A1").content, Content::Text("Area".into()));
    let notes = live.order().last().unwrap();
    assert_eq!(cell(notes, "A1").format.as_deref(), Some("percent1"));
    assert_eq!(live.value("dashboard", at("D1")), sheet_model::CellValue::Number(0.25));

    // The same file once more has nothing new, apart from what was not taken.
    let stamp = Stamp { seed: 8, ..stamp };
    let again = suggest((&kept, &was), &found, &live, (&why, &stamp), &mut Vec::new()).unwrap();
    let again = again.unwrap();
    assert!(put_in(&mut live, &mut doc.transact_mut(), &again).unwrap());
    let open = live.suggestions();
    let open = open.iter().find(|open| open.id == again.id).unwrap();
    let left: Vec<String> = open.changes.iter().map(|fit| fit.change.place(&live)).collect();
    assert_eq!(left, ["Dashboard!A1"]);
}

/// What accepting everything that was done in Excel leaves in the workbook, and the notes.
fn accepted(
    files: &sheet_live::Files,
    work: impl FnOnce(&mut Draft) -> Result<(), Refused>,
) -> (Session, Vec<String>) {
    let (_, before) = opened(files);
    let was = export(&before);
    let (excel_doc, mut excel) = opened(files);
    edit(&excel_doc, &mut excel, work);
    let kit = SheetKit::neutral();
    let found = edits(&was, &export(&excel), &kit).unwrap();
    let mut notes = found.notes.clone();
    let (doc, mut live) = opened(files);
    let person =
        Author { kind: AuthorKind::Person, name: "Robin".into(), other: Default::default() };
    let stamp = Stamp { author: person, now: support::NOW.into(), seed: 7 };
    let why = Why { reason: "Changed in Excel".into(), batch: None };
    let exported = Exported::new("a.sheet", &before);
    let made = suggest((&exported, &was), &found, &live, (&why, &stamp), &mut notes).unwrap();
    if let Some(made) = made {
        put_in(&mut live, &mut doc.transact_mut(), &made).unwrap();
        live.settle(&mut doc.transact_mut(), &[Pick::all(made.id.clone())], true).unwrap();
        assert!(live.suggestions().iter().all(|open| open.id != made.id));
    }
    (live, notes)
}

fn restyle(draft: &mut Draft, cell: &str, change: serde_json::Value) {
    let line = draft.sheet("dashboard").unwrap().at(at(cell)).unwrap();
    let style = draft.style_with(line.style.as_deref(), change.as_object().unwrap()).unwrap();
    draft.sheet("dashboard").unwrap().put(at(cell), Some(CellLine { style, fill: None, ..line }));
}

#[test]
fn looks_that_were_taken_away_go_here_as_well() {
    let mut files = example("harbour-kayaks.sheet");
    let line = json!({ "line": "thin" });
    let styles = json!({
        "version": 1,
        "styles": { "boxed": { "border": { "top": line, "bottom": line } } },
    });
    files.parts.insert("styles.json".into(), styles);
    let boxed = files.sheets.get_mut("dashboard").unwrap();
    let mut cell = boxed.at(at("A7")).unwrap();
    cell.style = Some("boxed".into());
    boxed.put(at("A7"), Some(cell));

    let (live, notes) = accepted(&files, |draft| {
        restyle(draft, "A6", json!({ "bold": false }));
        restyle(draft, "A7", json!({ "border": { "bottom": null } }));
        let sheet = draft.sheet("dashboard").unwrap();
        let mut date = sheet.at(at("B2")).unwrap();
        (date.content, date.format) = (Content::Number(46023.0), None);
        sheet.put(at("B2"), Some(date));
        Ok(())
    });
    assert_eq!(notes, Vec::<String>::new());
    let look = |cell: &str| {
        let line = &live.cells("dashboard")[&at(cell)];
        live.look(line, &live.value("dashboard", at(cell)))
    };
    assert_eq!(look("A6").bold, Some(false));
    let border = look("A7").border.unwrap();
    assert!(border.top.is_some() && border.bottom.is_none());
    let date = &live.cells("dashboard")[&at("B2")];
    assert_eq!((&date.content, &date.format), (&Content::Number(46023.0), &None));
}

#[test]
fn the_last_row_can_be_cleared() {
    let (live, notes) = accepted(&example("harbour-kayaks.sheet"), |draft| {
        for cell in ["A32", "B30", "C30"] {
            draft.sheet("dashboard").unwrap().put(at(cell), None);
        }
        Ok(())
    });
    let cleared = live.cells("dashboard").get(&at("A32"));
    assert!(cleared.is_none_or(|line| line.content == Content::Blank), "{cleared:?}");
    assert_eq!(notes, Vec::<String>::new());
}

#[test]
fn what_a_deleted_sheet_leaves_broken_in_excel_stays_whole_here() {
    let (_, live) = opened(&example("harbour-kayaks.sheet"));
    let (was, mut now) = (export(&live), export(&live));
    let id = now.book.workbook.sheets.iter().position(|own| own.id == "trips").unwrap();
    now.book.workbook.sheets.remove(id);
    now.book.sheets.remove("trips");
    let cells = &mut now.book.sheets.get_mut("dashboard").unwrap().cells;
    let mut line = cells.at(at("B8")).unwrap();
    line.content = formula("SUM(#REF!)");
    cells.put(at("B8"), Some(line));
    let found = edits(&was, &now, &SheetKit::neutral()).unwrap();
    assert!(found.is_empty(), "{:?}", found.cells);
    for says in ["The sheet Trips is not in the file", "Dashboard!B8"] {
        assert!(found.notes.iter().any(|note| note.contains(says)), "{:?}", found.notes);
    }
}

#[test]
fn what_reads_an_added_row_is_left_out_and_told() {
    let (live, notes) = accepted(&example("harbour-kayaks.sheet"), |draft| {
        let id = draft.add_sheet("Notes")?;
        draft.insert_lines("dashboard", Axis::Row, 8, 1)?;
        put(draft, "dashboard", "A8", Content::Text("Rate".into()));
        put(draft, "dashboard", "B8", Content::Number(2.0));
        put(draft, &id, "A1", formula("Dashboard!B8*2"));
        put(draft, &id, "A2", formula("Dashboard!B7*2"));
        let names = draft.book["names"].as_array_mut().unwrap();
        names.push(json!({ "name": "Rate", "ref": "Dashboard!$B$8" }));
        Ok(())
    });
    let notes_sheet = live.order().last().unwrap();
    assert_eq!(live.cells(notes_sheet)[&at("A2")].content, formula("Dashboard!B7*2"));
    assert!(!live.names().iter().any(|name| name.name == "Rate"));
    let told = notes.iter().find(|note| note.contains("read the added rows")).unwrap();
    assert!(told.contains("Notes!A1") && told.contains("Rate"), "{told}");
}

#[test]
fn a_comment_is_told_once_and_where_it_stands() {
    let mut files = example("harbour-kayaks.sheet");
    let thread = |row: &str, body: &str| {
        let author = json!({ "kind": "person", "name": "Sam" });
        let said =
            json!({ "id": "c-1", "author": author, "body": body, "createdAt": support::NOW });
        let cell = format!("B{}", &row[1..]);
        let anchor =
            json!({ "sheet": "dashboard", "from": [row, "c2"], "to": [row, "c2"], "a1": cell });
        json!({ "version": 1, "status": "open", "anchors": [anchor], "comments": [said] })
    };
    files.parts.insert("comments/c1.json".into(), thread("r9", "ok"));
    let found = after(&files, |draft| {
        draft.insert_lines("dashboard", Axis::Row, 5, 3)?;
        put(draft, "dashboard", "A5", Content::Text("New".into()));
        put(draft, "dashboard", "A6", Content::Text("New".into()));
        put(draft, "dashboard", "A7", Content::Text("New".into()));
        *draft.part("comments/c2.json") = thread("r7", "Not ok").as_object().unwrap().clone();
        Ok(())
    });
    // The one that was there moved with its row, and the new one is on another cell.
    let told: Vec<&str> = found.remarks.iter().map(|own| own.text.as_str()).collect();
    assert_eq!(told.len(), 1, "{:?}", found.remarks);
    assert!(told[0].ends_with("Not ok"));
}

/// The export with a few of its parts changed, or left out.
fn repacked(live: &Session, change: impl Fn(&str, String) -> Option<String>) -> Import {
    use std::io::{Cursor, Write};
    let kit = SheetKit::neutral();
    let model = Model::with_results(live.book(), &kit, live.results(), |at| live.value_at(at));
    let book = sheet_export::workbook(&model, true, &live.cases()).book;
    let file = sheet_export::write_xlsx(&book).unwrap();
    let mut package = zip::ZipArchive::new(Cursor::new(file)).unwrap();
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..package.len() {
        let part = package.by_index(i).unwrap();
        let name = part.name().unwrap().into_owned();
        if let Some(text) = change(&name, std::io::read_to_string(part).unwrap()) {
            out.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            out.write_all(text.as_bytes()).unwrap();
        }
    }
    support::import(&out.finish().unwrap().into_inner()).unwrap()
}

#[test]
fn an_answer_and_a_resolved_thread_are_told() {
    let mut files = example("bike-share.sheet");
    let id = files.parts.keys().find(|name| name.starts_with("comments/")).unwrap().clone();
    let said = files.parts.get_mut(&id).unwrap()["comments"].as_array_mut().unwrap();
    said.push(json!({ "id": "c-2", "author": { "kind": "claude", "name": "Claude" },
        "body": "From the _x000D_ count", "createdAt": support::NOW }));
    said.push(json!({ "id": "c-3", "author": { "kind": "person", "name": "Sam" },
        "body": "Check it\n\nSource: the 2026 survey", "createdAt": support::NOW }));
    let (_, live) = opened(&files);
    let was = export(&live);
    let [thread] = &was.book.comments.values().collect::<Vec<_>>()[..] else { panic!() };
    let said: Vec<_> =
        thread.comments.iter().map(|own| (&own.author.name[..], &own.body[..])).collect();
    assert_eq!((said[0].0, said[1]), ("Sam", ("AI", "From the _x000D_ count")));

    // A program without threads, such as LibreOffice, keeps only the note.
    let now = repacked(&live, |name, text| (!name.contains("threadedComment")).then_some(text));
    let found = edits(&was, &now, &SheetKit::neutral()).unwrap();
    assert!(found.is_empty() && found.remarks.is_empty(), "{:?}", found.remarks);

    let now = repacked(&live, |name, text| {
        let text = text.replace("is lost there.", "is lost there.\nKim: use 4.1 instead");
        (!name.contains("threadedComment")).then_some(text)
    });
    let found = edits(&was, &now, &SheetKit::neutral()).unwrap();
    let told: Vec<_> = found.remarks.iter().map(|own| (&own.author[..], &own.text[..])).collect();
    assert_eq!(told, [("Kim", "use 4.1 instead")]);

    let now = repacked(&live, |name, text| {
        Some(match name.contains("threadedComments/") {
            true => text
                .replacen("><text>", " done=\"1\"><text>", 1)
                .replace("</ThreadedComments>", "<threadedComment ref=\"B4\" personId=\"{0}\" id=\"{1}\"><text>Fine</text></threadedComment></ThreadedComments>"),
            false => text,
        })
    });
    let found = edits(&was, &now, &SheetKit::neutral()).unwrap();
    let told: Vec<_> = found.remarks.iter().map(|own| (&own.cell[..], &own.text[..])).collect();
    assert_eq!(told, [("Inputs!B4", "Fine")]);
    assert_eq!(found.notes, ["The comments on Inputs!B4 were resolved in Excel."]);
}

#[test]
fn a_renamed_sheet_is_the_same_one_and_another_in_its_place_is_not() {
    let (_, live) = opened(&example("harbour-kayaks.sheet"));
    let (was, mut now) = (export(&live), export(&live));
    let trips = &mut now.book.sheets.get_mut("trips").unwrap().cells;
    trips.name = "Tours".into();
    for chart in now.book.charts.values_mut() {
        for series in &mut chart.series {
            series.values = series.values.replace("Trips!", "Tours!");
        }
    }
    let trips = &mut now.book.sheets.get_mut("trips").unwrap().cells;
    let mut line = trips.at(at("D2")).unwrap();
    line.content = Content::Number(1.0);
    trips.put(at("D2"), Some(line));
    let found = edits(&was, &now, &SheetKit::neutral()).unwrap();
    assert_eq!(contents(&found), ["Trips!D2   1"]);
    assert_eq!(found.notes, ["The sheet Trips is called Tours in the file."]);

    // It has the number of the old one, and nothing else of it.
    let trips = &mut now.book.sheets.get_mut("trips").unwrap().cells;
    trips.cells = Default::default();
    trips.put(at("A1"), Some(CellLine::new(Content::Text("Packing list".into()))));
    let found = edits(&was, &now, &SheetKit::neutral()).unwrap();
    assert!(found.cells.is_empty());
    assert_eq!(found.sheets[0].name, "Tours");
}

#[test]
fn a_fill_stays_when_a_number_takes_the_place_of_a_formula() {
    let (live, notes) = accepted(&example("harbour-kayaks.sheet"), |draft| {
        put(draft, "dashboard", "B10", Content::Number(450.0));
        restyle(draft, "B10", json!({ "fill": "#ffff00" }));
        Ok(())
    });
    assert_eq!(notes, Vec::<String>::new());
    let line = &live.cells("dashboard")[&at("B10")];
    assert_eq!(line.content, Content::Number(450.0));
    assert!(live.look(line, &live.value("dashboard", at("B10"))).fill.is_some());
}

#[test]
fn a_range_that_lost_its_first_row_in_excel_is_not_made_shorter() {
    let (live, notes) = accepted(&example("harbour-kayaks.sheet"), |draft| {
        draft.remove_lines("dashboard", Axis::Row, 7, 7)?;
        put(draft, "dashboard", "D1", formula("SUM(B7:B9)*2"));
        put(draft, "dashboard", "D2", formula("SUM(B8:B9)*2"));
        Ok(())
    });
    assert!(!live.cells("dashboard").contains_key(&at("D1")));
    assert_eq!(live.cells("dashboard")[&at("D2")].content, formula("SUM(B9:B10)*2"));
    assert!(
        notes.iter().any(|n| n.contains("stay here") && n.contains("Dashboard!D1")),
        "{notes:?}"
    );
}

#[test]
fn formulas_do_not_read_what_is_only_in_the_file() {
    let (_, live) = opened(&example("harbour-kayaks.sheet"));
    let (was, mut now) = (export(&live), export(&live));
    let table = now.book.tables.values_mut().next().unwrap();
    table.name = "Tours".into();
    let name = |name: &str, refers: &str| {
        serde_json::from_value(json!({ "name": name, "ref": refers })).unwrap()
    };
    // The first is read before the one that it needs is left out.
    now.book.workbook.names.push(name("Twice", "=TourTotal*2"));
    now.book.workbook.names.push(name("TourTotal", "=SUM(Tours[Revenue])"));
    now.book.workbook.names.push(name("Share", "=LAMBDA(x,x/SUM(Tours[Revenue]))"));
    now.book.workbook.names.push(name("Rate", "=SUM(MAP(Tours[Revenue],LAMBDA(x,x*2)))"));
    let mut own: DefinedName = name("Twice", "=2");
    own.sheet = Some("trips".into());
    now.book.workbook.names.push(own);
    let put = |now: &mut Import, sheet: &str, cell: &str, text: &str| {
        let cells = &mut now.book.sheets.get_mut(sheet).unwrap().cells;
        let mut line = cells.at(at(cell)).unwrap_or_else(|| CellLine::new(Content::Blank));
        (line.content, line.fill) = (formula(text), None);
        cells.put(at(cell), Some(line));
    };
    put(&mut now, "dashboard", "B7", "SUM(Tours[Revenue])");
    put(&mut now, "dashboard", "B8", "Twice+1");
    put(&mut now, "trips", "D3", "[@Trips]*2");
    // The sheet has a name of its own that stays.
    put(&mut now, "trips", "H1", "Twice+1");
    put(&mut now, "trips", "H2", "RATE(12,-100,1000)");
    put(&mut now, "dashboard", "B10", "Trips!Twice+1");
    put(&mut now, "dashboard", "B12", "Share(B1)");
    put(&mut now, "dashboard", "B9", "LET(tours,B4,tours&B1)");
    let found = edits(&was, &now, &SheetKit::neutral()).unwrap();
    let kept = [
        "Dashboard!B9   =LET(tours,B4,tours&B1)",
        "Dashboard!B10  =Trips!Twice+1",
        "Trips!H1   =Twice+1",
        "Trips!H2   =RATE(12,-100,1000)",
    ];
    assert_eq!(contents(&found), kept);
    assert_eq!(found.names.len(), 1, "{:?}", found.names);
    let told = found.notes.join(" ");
    for cell in ["Dashboard!B7", "Dashboard!B8", "Trips!D3", "Dashboard!B12", "Twice", "Share"] {
        assert!(told.contains(cell), "{cell}: {told}");
    }
}

#[test]
fn whole_columns_are_whole_and_one_cell_can_be_left_of_a_range() {
    let found = after(&example("harbour-kayaks.sheet"), |draft| {
        draft.remove_lines("dashboard", Axis::Row, 1, 1)?;
        put(draft, "dashboard", "D1", formula("SUM(C:C)*2"));
        put(draft, "dashboard", "D2", formula("SUM(C1:C1)*2"));
        put(draft, "dashboard", "D3", formula("C1*2"));
        Ok(())
    });
    assert_eq!(contents(&found), ["Dashboard!D2   =SUM(C:C)*2", "Dashboard!D4   =C2*2"]);
}

#[test]
fn a_new_name_and_format_do_not_take_the_place_of_ones_made_here_since() {
    let files = example("harbour-kayaks.sheet");
    let (_, before) = opened(&files);
    let was = export(&before);
    let format = |draft: &mut Draft, code: &str| -> Result<(), Refused> {
        let name = draft.format_named(code)?;
        let mut line = draft.sheet("dashboard").unwrap().at(at("C11")).unwrap();
        line.format = Some(name);
        draft.sheet("dashboard").unwrap().put(at("C11"), Some(line));
        Ok(())
    };
    let (excel_doc, mut excel) = opened(&files);
    edit(&excel_doc, &mut excel, |draft| {
        format(draft, "0.000\" of all\"")?;
        let id = draft.add_sheet("Notes")?;
        put(draft, &id, "A1", Content::Number(2.0));
        let own = json!({ "name": "Rate", "ref": "Notes!$A$1", "sheet": id });
        draft.book["names"].as_array_mut().unwrap().push(own);
        Ok(())
    });
    let found = edits(&was, &export(&excel), &SheetKit::neutral()).unwrap();
    assert_eq!(found.names[0].sheet.as_deref(), Some("Notes"));
    let (doc, mut live) = opened(&files);
    edit(&doc, &mut live, |draft| draft.format_named("0.0000\" kg\"").map(|_| ()));
    let person =
        Author { kind: AuthorKind::Person, name: "Robin".into(), other: Default::default() };
    let stamp = Stamp { author: person, now: support::NOW.into(), seed: 7 };
    let why = Why { reason: "Changed in Excel".into(), batch: None };
    let exported = Exported::new("a.sheet", &before);
    let made = suggest((&exported, &was), &found, &live, (&why, &stamp), &mut Vec::new());
    let made = made.unwrap().unwrap();
    put_in(&mut live, &mut doc.transact_mut(), &made).unwrap();
    let open = live.suggestions();
    assert!(open[0].changes.iter().all(|fit| fit.stale.is_none()), "{:?}", open[0].changes);
    live.settle(&mut doc.transact_mut(), &[Pick::all(made.id)], true).unwrap();
    let line = &live.cells("dashboard")[&at("C11")];
    let shown = live.show(Some(line), &live.value("dashboard", at("C11")));
    assert_eq!(shown.text, "0.600 of all");
    let own = live.names().into_iter().find(|name| name.name == "Rate").unwrap();
    assert!(own.refers.contains("Notes"));
}

#[test]
fn ranges_over_several_sheets_and_down_a_new_one_are_checked_cell_by_cell() {
    let found = after(&example("harbour-kayaks.sheet"), |draft| {
        draft.remove_lines("trips", Axis::Row, 3, 3)?;
        let id = draft.add_sheet("Notes")?;
        put(draft, &id, "A1", formula("SUM(Trips!C1:D1)"));
        put(draft, &id, "A2", formula("SUM(Trips!C2:D2)"));
        put(draft, &id, "A3", formula("SUM(Trips!C3:D3)"));
        put(draft, &id, "A4", formula("SUM(Trips!C4:D4)"));
        put(draft, &id, "B1", formula("SUM(Dashboard:Trips!C3)"));
        put(draft, &id, "B2", formula("SUM(Trips!C1:Trips!C2)"));
        Ok(())
    });
    let own = found.sheets[0].cells.expand();
    let is_kept = |cell: &str| matches!(own[&at(cell)].content, Content::Formula(_));
    let kept = ["A1", "A2", "A3", "A4", "B1", "B2"].map(is_kept);
    assert_eq!(kept, [true, false, false, true, false, false], "{own:?}");
}

#[test]
fn a_formula_over_several_sheets_comes_along_while_they_stand_as_they_did() {
    let over = || formula("SUM(Dashboard:Trips!C3)");
    let found = after(&example("harbour-kayaks.sheet"), |draft| {
        put(draft, "dashboard", "B9", over());
        Ok(())
    });
    assert_eq!(contents(&found), ["Dashboard!B9   =SUM(Dashboard:Trips!C3)"]);
    let found = after(&example("harbour-kayaks.sheet"), |draft| {
        draft.remove_lines("trips", Axis::Row, 3, 3)?;
        put(draft, "dashboard", "B9", over());
        Ok(())
    });
    assert!(!contents(&found).iter().any(|own| own.contains("B9")), "{:?}", contents(&found));
}

#[test]
fn a_changed_scenario_is_told_and_one_whose_row_moved_is_not() {
    let files = example("bike-share.sheet");
    let is_told = |found: &Edits| found.notes.iter().any(|note| note.starts_with("Scenarios"));
    let found = after(&files, |draft| draft.insert_lines("inputs", Axis::Row, 3, 1));
    assert!(!is_told(&found), "{:?}", found.notes);
    let mut other = files.clone();
    let wet = other.parts.get_mut("scenarios/downside.json").unwrap();
    wet["overrides"][1]["value"] = json!(120);
    let (was, now) = (export(&opened(&files).1), export(&opened(&other).1));
    let found = edits(&was, &now, &SheetKit::neutral()).unwrap();
    assert!(is_told(&found) && found.is_empty(), "{:?}", found.notes);
}

#[test]
fn a_new_value_for_an_input_says_nothing_of_scenarios() {
    let (_, live) = opened(&example("bike-share.sheet"));
    let kit = SheetKit::neutral();
    let model = Model::with_results(live.book(), &kit, live.results(), |at| live.value_at(at));
    let mut book = sheet_export::workbook(&model, true, &live.cases()).book;
    // Excel changes the cell alone, and the Base that was exported keeps the value it had.
    let inputs = book.sheets.iter_mut().find(|own| own.name == "Inputs").unwrap();
    inputs.cells.get_mut(&at("B3")).unwrap().value = CellValue::Number(175.0);
    let now = support::import(&sheet_export::write_xlsx(&book).unwrap()).unwrap();
    assert!(now.notes.iter().any(|note| note.contains("Base")), "{:?}", now.notes);
    let found = edits(&export(&live), &now, &kit).unwrap();
    assert_eq!(contents(&found), ["Inputs!B3   175"]);
    assert!(!found.notes.iter().any(|note| note.contains("cenario")), "{:?}", found.notes);
}

#[test]
fn a_changed_filter_is_told() {
    let (_, live) = opened(&example("harbour-kayaks.sheet"));
    let was = export(&live);
    let now = repacked(&live, |name, text| {
        let is_table = name.starts_with("xl/tables/");
        Some(if is_table { text.replace("val=\"35\"", "val=\"34.5\"") } else { text })
    });
    let found = edits(&was, &now, &SheetKit::neutral()).unwrap();
    assert_eq!(found.notes, ["Filters changed in Excel on Trips, which is not suggested."]);
    // Excel does not filter again when a number changes, and that is no other filter.
    let now = repacked(&live, |name, text| {
        let is_sheet = name.starts_with("xl/worksheets/sheet");
        Some(if is_sheet { text.replacen(" hidden=\"1\"", "", 1) } else { text })
    });
    assert!(now.notes.iter().any(|note| note.contains("Left out the filters")));
    let found = edits(&was, &now, &SheetKit::neutral()).unwrap();
    assert!(!found.notes.iter().any(|note| note.contains("ilters")), "{:?}", found.notes);
}
