//! The example's dashboard, read from a workbook that is open and calculated.

use std::path::Path;

use serde_json::{Value, json};
use sheet_chart::Frame;
use sheet_kit::{SheetKit, Theme};
use sheet_live::board::{
    Asked, Board, Order, Shows, TableView, TileView, Way, Write, board, choose, csv, write,
};
use sheet_live::explain::{self, figures};
use sheet_live::route::Call;
use sheet_live::{Draft, Files, Session, Wire, build, chart, wire};
use sheet_model::cells::SheetCells;
use yrs::{Doc, Transact};

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

/// The example, with changes to its dashboard and the text of its cells.
fn open(change: impl FnOnce(&mut Value), cells: impl FnOnce(String) -> String) -> (Doc, Session) {
    let root = Path::new("../../examples/harbour-kayaks.sheet");
    let parse = |file: &str| -> Value { serde_json::from_str(&read(&root.join(file))).unwrap() };
    let Value::Object(book) = parse("workbook.json") else { panic!("workbook.json is an object") };
    let mut files = Files { book, sheets: Default::default(), parts: Default::default() };
    let front = cells(read(&root.join("sheets/dashboard.cells")));
    for (id, text) in [("dashboard", front), ("trips", read(&root.join("sheets/trips.cells")))] {
        files.sheets.insert(id.into(), SheetCells::read(&text).0);
    }
    for part in
        ["tables/trips.json", "charts/revenue-by-month.json", "charts/revenue-by-region.json"]
    {
        files.parts.insert(part.into(), parse(part));
    }
    let mut dashboard = parse("dashboards/dashboard.json");
    change(&mut dashboard);
    files.parts.insert("dashboards/dashboard.json".into(), dashboard);
    let doc = Doc::new();
    wire::write(&mut doc.transact_mut(), &Wire::changes(&Wire::default(), &files.wire()));
    let mut session = Session::new("t", SheetKit::neutral(), Box::new(sheet_calc::Engine::new()));
    session.sync(&doc);
    (doc, session)
}

fn example() -> (Doc, Session) {
    open(|_| (), |text| text)
}

fn seen(session: &Session) -> Board {
    board(session, "dashboard", &Asked::default()).unwrap()
}

fn tile<'a>(board: &'a Board, id: &str) -> &'a TileView {
    board.tiles.iter().find(|t| t.id == id).unwrap()
}

fn table(tile: &TileView) -> &TableView {
    let Shows::Table(table) = &tile.shows else { panic!("{tile:?}") };
    table
}

fn set(doc: &Doc, session: &mut Session, filter: &str, value: Value) {
    let chosen = choose(session, "dashboard", filter, &value).unwrap();
    let change = |draft: &mut Draft| {
        write(draft, chosen);
        Ok(())
    };
    let version = session.version();
    session.edit(&mut doc.transact_mut(), &version, |_| Ok(Vec::new()), change).unwrap();
}

#[test]
fn a_dashboard_shows_what_its_cells_hold() {
    let (_, session) = example();
    let board = seen(&session);
    assert_eq!((board.title.as_str(), board.filters.len()), ("Kayak trips 2026", 2));
    let takeaway = board.takeaway.as_ref().unwrap();
    assert!(takeaway.text.starts_with("Revenue is "), "{takeaway:?}");
    assert_eq!(takeaway.cell.as_deref(), Some("Dashboard!B13"));
    for tile in &board.tiles {
        assert_eq!((tile.problem.as_ref(), tile.waiting), (None, false), "{tile:?}");
    }

    let Shows::Kpi { value, compare, trend } = &tile(&board, "revenue").shows else { panic!() };
    assert!(value.as_ref().unwrap().starts_with('$'), "{value:?}");
    let compare = compare.as_ref().unwrap();
    assert_eq!(compare.label, "against budget");
    assert!(compare.text.ends_with('%') && compare.other.starts_with('$'), "{compare:?}");
    assert_eq!(compare.good, Some(compare.way == Way::Up));
    assert_eq!((trend.len(), &tile(&board, "revenue").cells[0][..]), (12, "Dashboard!B7"));
    let Shows::Kpi { compare, .. } = &tile(&board, "margin").shows else { panic!() };
    assert!(compare.as_ref().unwrap().text.ends_with(" pts"), "{compare:?}");

    let Shows::Chart { data, .. } = &tile(&board, "by-month").shows else { panic!() };
    let names: Vec<_> = data.series.iter().map(|s| s.name.as_str()).collect();
    assert_eq!((names, data.categories.len()), (vec!["Revenue", "Budget"], 12));
    assert_eq!((data.categories[0].text.as_str(), data.categories[0].date), ("Jan 2026", true));
    assert_eq!(data.formats["currency0"], "$#,##0");

    // What a chart is about are its numbers, and only then their names.
    assert_eq!(tile(&board, "by-month").cells[0], "Dashboard!B16:B27");
    // The formulas look the regions up in the filter's column. The months are looked up in another.
    let filter = |id| match &tile(&board, id).shows {
        Shows::Chart { filter, picks, .. } => (filter.as_deref(), picks.clone()),
        _ => panic!(),
    };
    let regions = ["Harbour", "Islands", "River"].map(|r| Some(r.to_string())).to_vec();
    assert_eq!(filter("by-region"), (Some("Dashboard!B1"), regions));
    assert_eq!(filter("by-month"), (None, vec![]));

    let trips = table(tile(&board, "trips-list"));
    assert_eq!((trips.rows.len(), trips.total), (10, 36));
    assert_eq!(
        trips.columns.iter().map(|c| c.number).collect::<Vec<_>>(),
        // A month is a date, which is not added up or aligned as a number.
        [false, false, true, true, true]
    );
    assert_eq!(trips.columns[1].filter.as_deref(), Some("Dashboard!B1"));
    let money = |row: &Vec<String>| row[3].replace(['$', ','], "").parse::<u32>().unwrap();
    assert!(trips.rows.windows(2).all(|pair| money(&pair[0]) >= money(&pair[1])));
}

#[test]
fn filters_reach_every_tile() {
    let (doc, mut session) = example();
    let before = seen(&session);
    assert_eq!(before.filters[0].options, ["Harbour", "Islands", "River"]);
    assert_eq!(before.filters[1].span, Some(("2026-01-01".into(), "2026-12-01".into())));

    set(&doc, &mut session, "region", json!("islands"));
    set(&doc, &mut session, "Period", json!({ "from": "2026-04-01", "to": "2026-06-30" }));
    let after = seen(&session);
    assert_eq!(after.filters[0].value, "Islands");
    assert_eq!(
        (&after.filters[1].value[..], after.filters[1].to.as_deref()),
        ("2026-04-01", Some("2026-06-30"))
    );
    let trips = table(tile(&after, "trips-list"));
    assert_eq!(trips.total, 3);
    assert!(trips.rows.iter().all(|row| row[1] == "Islands"));
    let total: u32 =
        trips.rows.iter().map(|r| r[3].replace(['$', ','], "").parse::<u32>().unwrap()).sum();
    let Shows::Kpi { value, .. } = &tile(&after, "revenue").shows else { panic!() };
    assert_eq!(value.as_ref().unwrap().replace(['$', ','], ""), total.to_string());

    set(&doc, &mut session, "Dashboard!B1", json!("all"));
    assert_eq!(table(tile(&seen(&session), "trips-list")).total, 9);
    // An empty cell is no choice either, and none of this moved the other filter.
    let version = session.version();
    let args = json!({ "blocks": [{ "at": "Dashboard!B1", "values": "" }] });
    build::write_range(&mut session, &mut doc.transact_mut(), &Call::direct(&version), args)
        .unwrap();
    assert_eq!(seen(&session).filters[0].value, "All");
}

#[test]
fn a_filter_refuses_what_it_cannot_hold() {
    let (_, session) = example();
    let why =
        |filter: &str, value: Value| choose(&session, "dashboard", filter, &value).unwrap_err().0;
    assert!(why("Region", json!("Lakes")).contains("All, Harbour, Islands, River"));
    assert!(why("Boat", json!("x")).contains("The filters are Region, Period"));
    assert!(why("Period", json!({ "from": "2026-05-01", "to": "2026-04-01" })).contains("after"));
    assert!(why("Period", json!("May")).contains("is not a date"));
    assert!(
        choose(&session, "trips", "Region", &json!("All")).unwrap_err().0.contains("no dashboard")
    );
}

#[test]
fn a_person_can_order_a_table_and_see_it_all() {
    let (_, session) = example();
    let mut asked = Asked::default();
    asked.sorts.insert("trips-list".into(), Order { column: "Month".into(), descending: false });
    asked.all.insert("trips-list".into());
    let all = board(&session, "dashboard", &asked).unwrap();
    let trips = table(tile(&all, "trips-list"));
    assert_eq!(
        (trips.rows.len(), &trips.rows[0][0][..], &trips.rows[35][0][..]),
        (36, "Jan 2026", "Dec 2026")
    );
}

#[test]
fn the_rows_of_a_tile_go_out_as_csv() {
    let (doc, mut session) = example();
    set(&doc, &mut session, "Region", json!("River"));
    let rows = |tile: &str| csv(&session, "dashboard", tile, &Asked::default()).unwrap();
    let table = rows("trips-list");
    assert!(table.starts_with("Month,Region,Trips,Revenue,Budget\r\n2026-07-01,River,"), "{table}");
    assert_eq!(table.lines().count(), 13);
    let chart = rows("by-month");
    assert!(chart.starts_with(",Revenue,Budget\r\n2026-01-01,"), "{chart}");
    assert_eq!(rows("revenue").lines().count(), 2);
    assert!(csv(&session, "dashboard", "about", &Asked::default()).is_err());
}

#[test]
fn a_tile_says_in_its_own_place_what_is_wrong() {
    let (_, session) = open(
        |board| {
            board["tiles"] = json!([
                { "id": "empty", "type": "kpi", "value": "Dashboard!D1" },
                { "id": "error", "type": "kpi", "value": "Dashboard!B12" },
                { "id": "zero", "type": "kpi", "value": "Dashboard!B7", "compare": { "to": "Dashboard!B8" } },
                { "id": "gone", "type": "kpi", "value": "Nowhere!A1" },
                { "id": "chart", "type": "chart", "chart": "nope" },
                { "id": "column", "type": "table", "source": "Trips", "columns": ["Boat"] },
                { "id": "rows", "type": "table", "source": "Trips" },
                { "id": "new", "type": "hologram" },
                { "id": "fine", "type": "note", "text": { "ref": "Dashboard!A7" }, "height": 40 }
            ]);
        },
        // A period without trips.
        |cells| {
            cells
                .replace("2026-12-31", "2026-01-02")
                .replace("2026-01-01  @input fmt:date", "2026-01-02  @input fmt:date")
        },
    );
    let board = seen(&session);
    let expected = [
        ("empty", "Its cell is empty."),
        ("error", "There is no value for this choice."),
        ("zero", "the other value is zero"),
        ("gone", "There is no sheet"),
        ("chart", "There is no chart here."),
        ("column", "has no column `Boat`"),
        ("rows", "No rows match the filters."),
        ("new", "cannot be read"),
    ];
    for (id, why) in expected {
        let problem = tile(&board, id).problem.as_deref().unwrap_or_default();
        assert!(problem.contains(why), "{id}: {problem}");
    }
    let Shows::Kpi { value, compare, .. } = &tile(&board, "zero").shows else { panic!() };
    assert_eq!((value.as_deref(), compare.is_none()), (Some("$0"), true), "the value still shows");
    let fine = tile(&board, "fine");
    assert_eq!((fine.problem.as_ref(), fine.height), (None, Some(12)));
    let Shows::Note { text } = &fine.shows else { panic!() };
    assert_eq!(text.text, "Revenue");
}

#[test]
fn a_wrong_filter_hides_nothing_and_says_so() {
    let (_, session) = open(|_| (), |cells| cells.replacen("\"All\"", "\"Lakes\"", 1));
    let board = seen(&session);
    assert!(board.filters[0].problem.as_ref().unwrap().contains("`Lakes` is not one of"));
    assert_eq!(table(tile(&board, "trips-list")).total, 36);
}

#[test]
fn a_chart_can_name_the_columns_of_a_table() {
    let (_, session) = example();
    let spec = json!({ "version": 1, "type": "scatter", "series": [
        { "name": "Trips", "x": "Trips[Trips]", "values": "trips[revenue]" }, { "values": "Trips[Boat]" }] });
    let (data, problems) =
        sheet_live::chart::data(&session, &serde_json::from_value(spec).unwrap());
    assert_eq!((data.series[0].x.len(), data.series[0].values.len()), (36, 36));
    assert_eq!(data.series[0].x_format.as_deref(), Some("#,##0"));
    assert_eq!(problems.len(), 1);
    assert!(problems[0].contains("Its columns are Month, Region"), "{problems:?}");
}

#[test]
fn a_filter_that_cannot_be_read_is_reported_and_the_rest_stays() {
    let slider = json!({ "cell": "Dashboard!B1", "control": "slider" });
    let add = |board: &mut Value| board["filters"].as_array_mut().unwrap().push(slider);
    let (_, session) = open(add, |text| text);
    let board = seen(&session);
    assert_eq!((board.filters.len(), board.tiles.is_empty()), (2, false));
    assert_eq!(board.problems, ["A filter cannot be read. A newer version may have made it."]);
}

#[test]
fn a_chart_is_drawn_from_the_cells() {
    let (doc, mut session) = example();
    let frame = Frame { width: 480.0, height: 260.0, whole: false };
    let draw = |session: &Session, id| {
        sheet_live::chart::picture(session, id, Theme::Dark, frame).map_err(|why| why.0)
    };
    let all = draw(&session, "revenue-by-month").unwrap();
    assert_eq!((all.spots.len(), &all.notes[..]), (12, &[][..]));
    set(&doc, &mut session, "Region", json!("River"));
    assert_ne!(draw(&session, "revenue-by-month").unwrap().svg, all.svg);
    assert_eq!(draw(&session, "gone").unwrap_err(), "There is no chart `gone`.");
}

fn with_filter(filter: Value) -> impl FnOnce(&mut Value) {
    move |board| board["filters"] = json!([filter])
}

#[test]
fn a_choice_of_formatted_values_is_found_again() {
    let months =
        json!({ "cell": "Dashboard!F1", "control": "choice", "columns": ["Trips[Month]"] });
    let (doc, mut session) = open(with_filter(months), |text| text);
    assert_eq!(seen(&session).filters[0].options.len(), 12);
    let third = seen(&session).filters[0].options[2].clone();
    set(&doc, &mut session, "Month", json!(third));
    let board = seen(&session);
    assert_eq!((&board.filters[0].value, &board.filters[0].problem), (&third, &None));
    assert_eq!(table(tile(&board, "trips-list")).total, 3);
}

#[test]
fn dates_that_are_not_set_or_not_dates_hide_nothing() {
    let period = json!({ "cell": "Dashboard!F1", "to": "Dashboard!F2", "control": "dates", "columns": ["Trips[Region]"] });
    let (_, session) = open(with_filter(period), |text| text);
    let board = seen(&session);
    assert_eq!((table(tile(&board, "trips-list")).total, &board.filters[0].problem), (36, &None));
    let (_, session) =
        open(|_| (), |cells| cells.replacen("2026-12-31  @input fmt:date", "\"June\"", 1));
    let board = seen(&session);
    assert_eq!(table(tile(&board, "trips-list")).total, 36);
    let why = board.filters[1].problem.as_deref();
    assert_eq!(why, Some("One of its cells does not hold a date."));
}

#[test]
fn what_is_gone_leaves_the_rows() {
    let area = json!({ "cell": "Dashboard!B1", "control": "toggle", "columns": ["Trips[Area]"] });
    let (_, session) = open(with_filter(area), |text| text);
    let board = seen(&session);
    assert_eq!(table(tile(&board, "trips-list")).total, 36);
    assert!(board.filters[0].problem.as_ref().unwrap().contains("Area"));

    let mut asked = Asked::default();
    asked.sorts.insert("trips-list".into(), Order { column: "Gone".into(), descending: false });
    let board = sheet_live::board::board(&session, "dashboard", &asked).unwrap();
    assert_eq!(table(tile(&board, "trips-list")).sort.as_ref().unwrap().column, "Revenue");
    let (_, session) = open(|b| b["tiles"][6]["sort"]["column"] = "Gone".into(), |text| text);
    let tile = tile(&seen(&session), "trips-list").clone();
    assert_eq!(
        (table(&tile).total, tile.problem.unwrap().contains("no column `Gone`")),
        (36, true)
    );
}

#[test]
fn a_filter_goes_by_its_own_name_before_its_column() {
    let two = json!([
        { "cell": "Dashboard!F1", "control": "choice", "label": "Home", "columns": ["Trips[Region]"] },
        { "cell": "Dashboard!F2", "control": "choice", "label": "Region", "columns": ["Trips[Month]"] }]);
    let (_, session) = open(|board| board["filters"] = two, |text| text);
    let at = |name: &str| {
        let chosen = choose(&session, "dashboard", name, &json!("All")).map_err(|why| why.0)?;
        let Write::Cell(at, _) = &chosen[0] else { return Err("not a cell".into()) };
        Ok(session.address("dashboard", at.range))
    };
    assert_eq!(at("region"), Ok("Dashboard!F2".to_string()));
    assert_eq!(at("Trips[Region]"), Ok("Dashboard!F1".to_string()));
    assert_eq!(at(""), Err("There is no filter ``. The filters are Home, Region.".to_string()));
}

#[test]
fn a_plain_range_ends_with_its_own_rows_and_text_stays_text() {
    let source = |board: &mut Value| {
        let tile = board["tiles"][6].as_object_mut().unwrap();
        tile.insert("source".into(), "Dashboard!I1:J1000".into());
        tile.shift_remove("columns");
        tile.shift_remove("sort");
    };
    let rows = "I1   \"Name\"\nJ1   \"Size\"\nI2   \"=1+1\"\nJ2   -5\n";
    let (_, session) = open(source, |cells| cells + rows);
    let board = seen(&session);
    assert_eq!(table(tile(&board, "trips-list")).total, 1);
    let csv = csv(&session, "dashboard", "trips-list", &Asked::default()).unwrap();
    assert_eq!(csv, "Name,Size\r\n'=1+1,-5\r\n");
}

#[test]
fn days_that_read_the_same_are_told_apart() {
    let list = "A40  2026-01-01  @input fmt:month\nA41  2026-01-15  @input fmt:month\n\
        A42  2026-02-01  @input fmt:month\n\
        A43  46082.5  @input fmt:date\nA44  46082.75  @input fmt:date\n";
    let (_, session) = open(
        |board| {
            board["filters"] = json!([
                { "cell": "Dashboard!B1", "control": "choice", "options": "Dashboard!A40:A44" }
            ]);
        },
        |text| text + list,
    );
    assert_eq!(
        seen(&session).filters[0].options,
        ["2026-01-01", "2026-01-15", "Feb 2026", "2026-03-01 12:00:00", "2026-03-01 18:00:00"]
    );
}

#[test]
fn a_chart_of_a_column_sets_the_filter_of_that_column() {
    let (doc, mut session) = open(
        |board| {
            board["filters"] = json!([
                { "cell": "Dashboard!B1", "control": "choice", "columns": ["Trips[Month]"] }
            ]);
            board["tiles"] = json!([{ "id": "months", "type": "chart", "chart": "months" }]);
        },
        |text| text,
    );
    let chart = json!({ "id": "months", "type": "column", "categories": "Trips[Month]",
        "series": [{ "name": "Revenue", "values": "Trips[Revenue]" }] });
    let version = session.version();
    sheet_live::show::add_chart(
        &mut session,
        &mut doc.transact_mut(),
        &Call::direct(&version),
        chart,
    )
    .unwrap();
    let board = seen(&session);
    let Shows::Chart { filter, picks, .. } = &board.tiles[0].shows else { panic!() };
    assert_eq!((filter.as_deref(), picks.len()), (Some("Dashboard!B1"), 36));
    assert_eq!(picks[0].as_deref(), Some("Jan 2026"));
}

#[test]
fn a_value_in_a_table_is_an_option_however_it_is_written() {
    let list = "A40  2026-01-01  @input fmt:date\nA41  2026-02-01  @input fmt:date\n";
    let (_, session) = open(
        |board| {
            board["filters"] = json!([{ "cell": "Dashboard!B1", "control": "choice",
                "columns": ["Trips[Month]"], "options": "Dashboard!A40:A41" }]);
        },
        |text| text + list,
    );
    let mut asked = Asked::default();
    asked.sorts.insert("trips-list".into(), Order { column: "Month".into(), descending: false });
    let board = board(&session, "dashboard", &asked).unwrap();
    let trips = table(tile(&board, "trips-list"));
    assert_eq!(trips.rows[0][0], "Jan 2026");
    assert_eq!(trips.columns[0].picks[0].as_ref(), Some(&board.filters[0].options[0]));
    assert_eq!(trips.columns[0].picks[9], None);
}

#[test]
fn the_figures_of_a_tile_come_with_their_cells() {
    let (_doc, session) = open(
        |file| {
            file["tiles"][7]["text"] = json!({ "ref": "Dashboard!B13" });
        },
        |text| text,
    );
    // What cannot be read of a tile does not hide the rest.
    let (_other, broken) = open(
        |file| {
            file["tiles"][0]["trend"] = "Trips[Gone]".into();
            file["tiles"][0]["compare"]["to"] = "gone".into();
            file["tiles"][0]["format"] = "percent1".into();
        },
        |text| text,
    );
    let shown = figures(&broken, "dashboard", "revenue", &Asked::default()).unwrap();
    assert_eq!((shown.main.as_deref(), shown.groups.len()), (Some("Dashboard!B7"), 0));
    assert_eq!(shown.shows.as_deref(), Some("31781500.0%"));
    let of = |tile: &str, asked: Value| {
        let asked = serde_json::from_value(asked).unwrap();
        figures(&session, "dashboard", tile, &asked).unwrap()
    };
    let revenue = of("revenue", json!({}));
    assert_eq!(revenue.title.as_deref(), Some("Revenue"));
    assert_eq!(revenue.main.as_deref(), Some("Dashboard!B7"));
    let names: Vec<_> = revenue.groups.iter().map(|g| (g.name.as_str(), g.figures.len())).collect();
    assert_eq!(names, [("Compared with", 1), ("Trend", 12)]);
    assert_eq!(revenue.groups[0].figures[0].cell, "Dashboard!C7");
    assert_eq!(revenue.groups[0].figures[0].name, "against budget");
    assert_eq!(revenue.groups[1].figures[0].name, "Jan 2026");

    let chart = of("by-month", json!({}));
    assert_eq!(chart.main, None);
    assert_eq!(chart.title.as_deref(), Some("Revenue by month"));
    let first = &chart.groups[0].figures[0];
    assert_eq!((first.name.as_str(), first.cell.as_str()), ("Jan 2026", "Dashboard!B16"));

    // The rows of a table as the person has them, by the names in front of their numbers.
    let order = json!({ "sorts": { "trips-list": { "column": "Trips", "descending": false } } });
    let list = of("trips-list", order);
    let names: Vec<_> = list.groups.iter().map(|g| g.name.as_str()).collect();
    assert_eq!(names, ["Trips", "Revenue", "Budget"]);
    let shown = seen(&session);
    let all = table(tile(&shown, "trips-list")).total;
    assert!(list.groups.iter().all(|g| g.figures.len() + g.more == all), "{list:?}");
    assert!(list.groups[0].figures[0].name.contains(" 2026, "), "{list:?}");

    // A text among the numbers of a column leaves the numbers in the list.
    let (_mixed, mixed) = open(
        |file| {
            file["tiles"][6]["source"] = "Dashboard!A15:D27".into();
            file["tiles"][6]["columns"] = json!(["Month", "Budget"]);
            file["tiles"][6]["sort"] = json!({ "column": "Month" });
            file["tiles"][6]["rows"] = 12.into();
        },
        |text| text.replace("A29  ", "C17  \"n/a\"  @calc\nA29  "),
    );
    let listed = figures(&mixed, "dashboard", "trips-list", &Asked::default()).unwrap();
    assert_eq!((listed.groups.len(), listed.groups[0].figures.len()), (1, 11), "{listed:?}");
    assert_eq!(listed.groups[0].figures[1].name, "Mar 2026");
    let note = of("about", json!({}));
    assert_eq!((note.main.as_deref(), note.groups.len()), (Some("Dashboard!B13"), 0));
    let gone = figures(&session, "dashboard", "nothing", &Asked::default());
    assert_eq!(gone.unwrap_err().0, "There is no such tile.");
}

#[test]
fn a_figure_is_explained_back_to_the_values_that_someone_typed() {
    let (_doc, session) = example();
    let model = explain::model(&session);
    let of = |text: &str| explain::cell(&session, &model, text);
    let revenue = of("Dashboard!B7").unwrap();
    assert_eq!(revenue["kind"], "formula");
    assert_eq!(revenue["cell"]["shows"], json!(["$317,815"]));
    assert!(revenue["reads"].as_array().is_some_and(|reads| !reads.is_empty()));
    assert!(revenue["inputs"].as_array().is_some_and(|inputs| !inputs.is_empty()));
    let first = explain::followed(&session, "Dashboard!B7", None).unwrap();
    let spot = serde_json::from_value(first["spot"].clone()).unwrap();
    let again = explain::followed(&session, "Trips!A1", Some(spot)).unwrap();
    assert_eq!(again, first);
    let gone = Some(("dashboard".into(), "rgone".into(), "c1".into()));
    let gone = explain::followed(&session, "Dashboard!B7", gone).unwrap_err();
    assert_eq!(gone.0, "This cell was deleted.");
    assert!(of("Dashboard!B7:B8").unwrap_err().0.contains("takes one cell"));
}

#[test]
fn an_error_among_the_names_of_rows_is_not_a_figure() {
    for columns in [["Region", "Revenue", "Cost"], ["Revenue", "Region", "Cost"]] {
        let (_doc, session) = open(
            |file| {
                file["tiles"][6]["source"] = "Dashboard!A29:C32".into();
                file["tiles"][6]["columns"] = json!(columns);
                file["tiles"][6]["sort"] = json!({ "column": "Cost" });
            },
            |text| text.replace("A31  \"Islands\"", "A31  =NA()"),
        );
        let listed = figures(&session, "dashboard", "trips-list", &Asked::default()).unwrap();
        let groups: Vec<_> =
            listed.groups.iter().map(|g| (g.name.as_str(), g.figures.len())).collect();
        assert_eq!(groups, [("Revenue", 3), ("Cost", 3)]);
        let names: Vec<_> = listed.groups[0].figures.iter().map(|f| f.name.as_str()).collect();
        assert!(names.contains(&"Harbour") && names.contains(&"#N/A"), "{names:?}");
    }
}

#[test]
fn whoever_makes_a_chart_hears_that_a_series_is_all_zeros() {
    let doubts = |session: &Session| {
        chart::doubts(session, &chart::spec(session, "revenue-by-month").unwrap())
    };
    let (_doc, fine) = example();
    assert_eq!(doubts(&fine), Vec::<String>::new());
    let (_doc, none) = open(|_| (), |cells| cells.replacen("\"All\"", "\"Lakes\"", 1));
    assert!(doubts(&none)[0].starts_with("Every value of Revenue is 0."), "{:?}", doubts(&none));
}
