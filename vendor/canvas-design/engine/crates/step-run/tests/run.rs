//! On a real DuckDB, which `node plugin/duckdb.mjs` fetches.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use step_plan::{Plan, Setting, Step};
use step_run::{DuckDb, Kind, Missing, Options, ResultState, Runner, State};

const LONG: Duration = Duration::from_secs(60);

fn found() -> DuckDb {
    DuckDb::find().expect("DuckDB is not here. Get it with: node plugin/duckdb.mjs")
}

struct Place {
    at: PathBuf,
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.at);
    }
}

impl Place {
    fn new(name: &str) -> Place {
        let at = std::env::temp_dir().join(format!("step-run-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&at);
        fs::create_dir_all(at.join("project")).unwrap();
        Place { at }
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.at.join("project").join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn results(&self) -> PathBuf {
        self.at.join("project/results")
    }

    fn open(&self) -> Arc<Runner> {
        self.open_with(|_| {})
    }

    fn open_with(&self, change: impl Fn(&mut Options)) -> Arc<Runner> {
        let mut options = Options::new(
            &self.at.join("project"),
            &self.at.join("store"),
            &self.results(),
            found(),
        );
        change(&mut options);
        Runner::open(options).unwrap()
    }
}

fn step(name: &str, sql: &str, needs: &[&str], reads: &[&str]) -> Step {
    let all = |all: &[&str]| all.iter().map(|s| s.to_string()).collect();
    Step {
        name: name.into(),
        sql: sql.into(),
        needs: all(needs),
        reads: all(reads),
        ..Step::default()
    }
}

fn plan(steps: Vec<Step>) -> Plan {
    Plan { version: 1, settings: vec![], steps }
}

fn loans(place: &Place) -> Plan {
    place.write("loans.csv", "member,days\nAda,3\nBo,20\nCy,40\n");
    let mut late = step("late", "select * from days where days > 14 -- two weeks", &["days"], &[]);
    late.result = true;
    let mut odd = step("odd", "select * from days where days < 0", &["days"], &[]);
    odd.must_be_empty = true;
    plan(vec![
        step("loans", "from read_csv('loans.csv', all_varchar = true)", &[], &["loans.csv"]),
        step("days", "select member, days::int as days\nfrom loans", &["loans"], &[]),
        late,
        odd,
    ])
}

fn ask(runner: &Arc<Runner>, plan: &Plan, step: &str) -> step_run::Answer {
    runner.ask(plan, step, 0, 100, LONG).unwrap()
}

fn cells(answer: &step_run::Answer) -> Vec<Vec<&str>> {
    let cell = |c: &Option<String>| -> &'static str {
        Box::leak(c.clone().unwrap_or("-".into()).into_boxed_str())
    };
    answer.rows.iter().map(|row| row.iter().map(cell).collect()).collect()
}

#[test]
fn shows_the_rows_of_a_step() {
    let place = Place::new("rows");
    let (runner, plan) = (place.open(), loans(&place));
    let late = ask(&runner, &plan, "Late");
    assert_eq!(late.state, State::Ready);
    assert_eq!(late.count, Some(2));
    assert_eq!(late.columns[1].kind, "INTEGER");
    assert_eq!(cells(&late), [["Bo", "20"], ["Cy", "40"]]);
    let second = runner.ask(&plan, "late", 1, 1, LONG).unwrap();
    assert_eq!(cells(&second), [["Cy", "40"]]);
    let states: Vec<State> = runner.states(&plan).unwrap().iter().map(|s| s.state).collect();
    assert_eq!(states, [State::Ready, State::Ready, State::Ready, State::None]);
}

#[test]
fn runs_again_only_what_changed() {
    let place = Place::new("again");
    let (runner, mut plan) = (place.open(), loans(&place));
    let first = runner.run(&plan);
    assert!(first.ok, "{first:?}");
    assert_eq!(first.ran, ["loans", "days", "late", "odd"]);
    assert_eq!(runner.run(&plan).ran, [""; 0]);

    // An edit runs that step, and what follows from it.
    plan.steps[2].sql = "select * from days where days > 30".into();
    assert_eq!(runner.results(&plan).unwrap()[0].state, ResultState::Old);
    assert_eq!(runner.states(&plan).unwrap()[2].state, State::Old);
    assert_eq!(runner.run(&plan).ran, ["late"]);
    assert_eq!(runner.results(&plan).unwrap()[0].state, ResultState::Ready);
    // Undoing it finds the earlier rows, also in a program that starts anew.
    plan.steps[2].sql = "select * from days where days > 14 -- two weeks".into();
    drop(runner);
    let runner = place.open();
    assert_eq!(runner.run(&plan).ran, [""; 0]);
    assert_eq!(runner.results(&plan).unwrap()[0].rows, 2);

    // The same content under a new date is no change. Other content is.
    place.write("loans.csv", "member,days\nAda,3\nBo,20\nCy,40\n");
    assert_eq!(runner.run(&plan).ran, [""; 0]);
    place.write("loans.csv", "member,days\nAda,3\nBo,20\nCy,10\n");
    assert_eq!(runner.states(&plan).unwrap()[2].state, State::Old);
    assert_eq!(runner.run(&plan).ran, ["loans", "days", "late", "odd"]);
    assert_eq!(runner.results(&plan).unwrap()[0].rows, 1);
}

#[test]
fn a_setting_changes_the_steps_that_use_it() {
    let place = Place::new("setting");
    let runner = place.open();
    place.write("a/x.csv", "n\n1\n");
    place.write("b/x.csv", "n\n2\n");
    let make = |month: &str| {
        let mut read = step(
            "x",
            "from read_csv(getvariable('m') || '/x.csv')",
            &[],
            &[&format!("{month}/x.csv")],
        );
        read.settings = vec!["M".into()];
        let mut plan = plan(vec![read, step("y", "select 1 as y", &[], &[])]);
        plan.steps[0].result = true;
        plan.steps[1].result = true;
        plan.settings = vec![Setting { name: "m".into(), sql: format!("'{month}'") }];
        plan
    };
    assert_eq!(runner.run(&make("a")).ran, ["x", "y"]);
    assert_eq!(runner.run(&make("b")).ran, ["x"]);
    assert_eq!(cells(&ask(&runner, &make("b"), "x")), [["2"]]);
    assert_eq!(cells(&ask(&runner, &make("a"), "x")), [["1"]]);
    let mut bad = make("a");
    bad.settings[0].sql = "nope()".into();
    let error = runner.run(&bad).error.unwrap();
    assert!(error.message.contains("The setting m has no value"), "{error}");
}

#[test]
fn names_the_step_the_column_and_the_row() {
    let place = Place::new("blame");
    let (runner, mut plan) = (place.open(), loans(&place));
    assert!(runner.run(&plan).ok);
    let before = fs::read(place.results().join("late.parquet")).unwrap();

    place.write("loans.csv", "member,days\nAda,3\nBo,twenty\nCy,40\n");
    let outcome = runner.run(&plan);
    let error = outcome.error.unwrap();
    assert!(!outcome.ok && outcome.results.is_empty());
    assert_eq!((error.step.as_str(), error.within.as_deref()), ("days", Some("loans")));
    assert_eq!((error.column.as_deref(), error.row), (Some("days"), Some(2)));
    assert_eq!(error.value.as_deref(), Some("twenty"));
    // The last good result is where it was, and its rows can still be shown.
    assert_eq!(fs::read(place.results().join("late.parquet")).unwrap(), before);
    let late = ask(&runner, &plan, "late");
    assert_eq!((late.state, late.count), (State::Failed, Some(2)));
    assert_eq!(late.error.unwrap().step, "days");
    let states: Vec<State> = runner.states(&plan).unwrap().iter().map(|s| s.state).collect();
    assert_eq!(states, [State::Ready, State::Failed, State::Old, State::Old]);

    place.write("loans.csv", "member,nights\nAda,3\n");
    let error = runner.run(&plan).error.unwrap();
    assert_eq!((error.step.as_str(), error.column.as_deref()), ("days", Some("days")));

    // Read with a type straight from the file.
    place.write("loans.csv", "member,days\nAda,3\nBo,twenty\n");
    plan.steps[0].sql = "from read_csv('loans.csv', types = {'days': 'INT'})".into();
    let error = runner.run(&plan).error.unwrap();
    assert_eq!((error.step.as_str(), error.file.as_deref()), ("loans", Some("loans.csv")));
    assert_eq!((error.column.as_deref(), error.row), (Some("days"), Some(2)));

    fs::remove_file(place.at.join("project/loans.csv")).unwrap();
    assert_eq!(runner.run(&plan).error.unwrap().step, "loans");
}

#[test]
fn a_failed_check_hands_nothing_over() {
    let place = Place::new("check");
    let (runner, plan) = (place.open(), loans(&place));
    assert!(runner.run(&plan).ok);
    place.write("loans.csv", "member,days\nAda,-3\nBo,20\n");
    let outcome = runner.run(&plan);
    assert!(!outcome.ok);
    let [check] = outcome.failed_checks.as_slice() else { panic!("{outcome:?}") };
    assert_eq!((check.step.as_str(), check.count), ("odd", 1));
    assert_eq!(check.columns[1].name, "days");
    assert_eq!(check.rows, [[Some("Ada".to_string()), Some("-3".to_string())]]);
    let results = runner.results(&plan).unwrap();
    assert_eq!((results[0].state, results[0].rows), (ResultState::Old, 2));
    assert_eq!(cells(&ask(&runner, &plan, "odd")), [["Ada", "-3"]]);
}

#[test]
fn a_note_says_where_a_result_came_from() {
    let place = Place::new("note");
    let (runner, mut plan) = (place.open(), loans(&place));
    plan.steps[2].sql =
        "select sum(days) as days, 1.50::decimal(18,2) as fee from days where days > 14".into();
    assert!(runner.run(&plan).ok);
    let note = fs::read_to_string(place.results().join("late.json")).unwrap();
    let note: step_run::Note = serde_json::from_str(&note).unwrap();
    let kinds: Vec<_> = note.columns.iter().map(|c| (c.kind, c.of.as_str())).collect();
    assert_eq!(kinds, [(Kind::Whole, "BIGINT"), (Kind::Decimal, "DECIMAL(18,2)")]);
    assert_eq!((note.format.as_str(), note.rows), ("table-result.v1", 1));
    assert_eq!((note.checks.as_deref(), &note.checked), (Some("passed"), &vec!["odd".to_string()]));
    assert_eq!(note.from[0].name, "loans.csv");
    assert!(note.from[0].fingerprint.as_ref().unwrap().starts_with("sha256:"));
    let by: Vec<&str> = note.by.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(by, ["loans", "days", "late"]);
    assert_eq!(note.by[2].text, plan.steps[2].sql);
    assert!(note.made.ends_with('Z') && note.made.len() == 20, "{}", note.made);
    let left: Vec<_> = fs::read_dir(place.results()).unwrap().flatten().collect();
    assert_eq!(left.len(), 2, "{left:?}");
}

/// Ask DuckDB itself, as another program would.
fn duckdb(place: &Place, sql: &str) -> String {
    let mut ask = std::process::Command::new(found().program);
    let done = ask.args(["-csv", "-noheader", "-c", sql]).current_dir(place.results()).output();
    String::from_utf8(done.unwrap().stdout).unwrap().trim().replace("\r\n", "\n")
}

#[test]
fn rows_and_their_note_have_the_same_id() {
    let place = Place::new("id");
    let (runner, mut plan) = (place.open(), loans(&place));
    let note = || {
        let note = fs::read_to_string(place.results().join("late.json")).unwrap();
        serde_json::from_str::<step_run::Note>(&note).unwrap()
    };
    let id = || {
        let sql = "select decode(value) from parquet_kv_metadata('late.parquet') \
                   where decode(key) = 'result'";
        duckdb(&place, sql)
    };
    assert!(runner.run(&plan).ok);
    let first = note();
    assert_eq!(id(), first.id);
    let rows = || fs::metadata(place.results().join("late.parquet")).unwrap().modified().unwrap();
    let written = rows();
    // The same rows only get a new note, so the id has to stay.
    std::thread::sleep(Duration::from_millis(1100));
    assert!(runner.run(&plan).ok);
    assert_eq!((note().id, id(), rows()), (first.id.clone(), first.id.clone(), written));
    assert_ne!(note().made, first.made);
    plan.steps[2].sql = "select * from days where days > 30".into();
    assert!(runner.run(&plan).ok);
    assert_ne!(note().id, first.id);
    assert_eq!(id(), note().id);
}

#[test]
fn writes_what_programs_read_differently_as_text() {
    let place = Place::new("other");
    let runner = place.open();
    let mut odd = step(
        "odd",
        "select time '09:30' as at, [1, 2] as list, interval 90 minute as long, \
         timestamp '2026-12-30 09:05' as made, 0.5::double as part, true as yes",
        &[],
        &[],
    );
    odd.result = true;
    let outcome = runner.run(&plan(vec![odd]));
    assert!(outcome.ok, "{outcome:?}");
    let note = fs::read_to_string(place.results().join("odd.json")).unwrap();
    assert!(!note.contains("checks"), "{note}");
    let note: step_run::Note = serde_json::from_str(&note).unwrap();
    let columns: Vec<_> = note.columns.iter().map(|c| (c.kind, c.of.as_str())).collect();
    let expected = [
        (Kind::Other, "TIME"),
        (Kind::Other, "INTEGER[]"),
        (Kind::Other, "INTERVAL"),
        (Kind::DateTime, "TIMESTAMP"),
        (Kind::Number, "DOUBLE"),
        (Kind::Bool, "BOOLEAN"),
    ];
    assert_eq!(columns, expected);
    let sql = "select typeof(\"at\"), \"at\"::time, typeof(list), list::integer[], long::interval from 'odd.parquet'";
    assert_eq!(duckdb(&place, sql), "VARCHAR,09:30:00,VARCHAR,\"[1, 2]\",01:30:00");
}

#[test]
fn refuses_results_that_would_share_a_file() {
    let place = Place::new("share");
    let (runner, mut plan) = (place.open(), two_results(&place));
    plan.steps[4].name = "Late!".into();
    let outcome = runner.run(&plan);
    let error = outcome.error.unwrap();
    assert_eq!((error.step.as_str(), outcome.ran.len()), ("late", 0));
    assert!(error.message.contains("late.parquet"), "{error}");
    // Rows still show, and both steps say it.
    assert_eq!(ask(&runner, &plan, "Late!").state, State::Ready);
    let states = runner.states(&plan).unwrap();
    let refused: Vec<bool> = states.iter().map(|s| s.refused.is_some()).collect();
    assert_eq!(refused, [false, false, true, false, true]);
    plan.steps[4].name = "nul".into();
    assert_eq!(runner.run(&plan).error.unwrap().step, "nul");
    plan.steps[4].name = "names".into();
    assert!(runner.run(&plan).ok);
}

#[test]
fn takes_away_results_that_no_step_gives() {
    let place = Place::new("clear");
    let there = || {
        let files = fs::read_dir(place.results()).unwrap().flatten();
        let mut files: Vec<_> = files.map(|f| f.file_name().into_string().unwrap()).collect();
        files.sort();
        files
    };
    let mut plan = two_results(&place);
    assert!(place.open().run(&plan).ok);
    plan.steps[4].result = false;
    // A folder that others use too keeps everything, and does not tell of their results.
    let runner = place.open();
    assert!(runner.run(&plan).ok);
    assert_eq!((there().len(), runner.results(&plan).unwrap().len()), (4, 1));
    // Not ours: a note of another kind, one without its rows' size, and files with no note.
    fs::write(place.results().join("mine.json"), "{}").unwrap();
    fs::write(place.results().join("mine.parquet"), "x").unwrap();
    let names = fs::read_to_string(place.results().join("names.json")).unwrap();
    fs::write(place.results().join("swapped.json"), names.replace("\"names\"", "\"swapped\""))
        .unwrap();
    fs::write(place.results().join("swapped.parquet"), "of somebody else").unwrap();
    let runner = place.open_with(|options| options.only_these = true);
    assert_eq!(runner.results(&plan).unwrap().len(), 3);
    // Not after a run that failed.
    let good = std::mem::replace(&mut plan.steps[2].sql, "select nothing from days".into());
    assert!(!runner.run(&plan).ok);
    assert_eq!(there().len(), 8);
    plan.steps[2].sql = good;
    assert!(runner.run(&plan).ok);
    let left = [
        "late.json",
        "late.parquet",
        "mine.json",
        "mine.parquet",
        "swapped.json",
        "swapped.parquet",
    ];
    assert_eq!(there(), left);
}

#[test]
fn says_why_there_is_no_result() {
    let place = Place::new("missing");
    let (runner, plan) = (place.open(), loans(&place));
    assert_eq!(runner.missing(&plan, "late"), Some(Missing::NotRun));
    assert_eq!(runner.missing(&plan, "days"), Some(Missing::NotAResult));
    assert_eq!(runner.missing(&plan, "weeks"), Some(Missing::NoStep));
    assert!(runner.run(&plan).ok);
    assert_eq!(runner.missing(&plan, "late"), None);
}

/// A plan that saves what `late` has under the month.
fn saving(place: &Place, path: &str) -> Plan {
    let mut plan = loans(place);
    plan.settings = vec![Setting { name: "month".into(), sql: "'2026-10'".into() }];
    plan.steps[2].save = Some(path.into());
    plan
}

#[test]
fn saves_a_workbook_with_numbers_and_codes() {
    let place = Place::new("workbook");
    let (runner, mut plan) = (place.open(), saving(&place, "reports/late {month}.xlsx"));
    plan.steps[2].sql = "select 12.50::decimal(18, 2) as fee, '0042' as code, \
        date '2026-10-01' as day, 1234567890123456 as long, sum(days) as days, \
        'inf'::double as none, timestamp '2026-10-01 09:30' as at from days"
        .into();
    let outcome = runner.run(&plan);
    assert!(outcome.ok, "{outcome:?}");
    assert_eq!(outcome.saved[0].file, "reports/late 2026-10.xlsx");
    assert_eq!(outcome.saved[0].moved, None);
    let excel = found().excel.unwrap();
    let load = format!("load '{}'; ", excel.display());
    let sql = "from read_xlsx('../reports/late 2026-10.xlsx')";
    // The dates come back as dates, so the formats that were put in are read.
    assert_eq!(
        duckdb(&place, &format!("{load}{sql}")),
        "12.5,0042,2026-10-01,1234567890123456,63.0,NULL,2026-10-01 09:30:00"
    );
    // Wide enough for each value, and 12.50 keeps its last digit.
    let part = |part: &str| {
        let book = place.at.join("project/reports/late 2026-10.xlsx");
        // Any program that reads a zip will do.
        let done = std::process::Command::new("unzip").arg("-p").arg(book).arg(part).output();
        done.ok()
            .filter(|done| done.status.success())
            .map(|done| String::from_utf8(done.stdout).unwrap())
    };
    if let (Some(sheet), Some(styles)) = (part("xl/worksheets/sheet1.xml"), part("xl/styles.xml")) {
        assert!(sheet.contains(r#"<col min="7" max="7" width="21" customWidth="1"/></cols>"#));
        assert!(sheet.contains(r#"<c r="A2" s="6"><v>12.50</v>"#), "{sheet}");
        assert!(styles.contains(r#"<numFmt numFmtId="164" formatCode="0.00"/>"#), "{styles}");
    }
    let kinds = "select typeof(columns(*)) from read_xlsx('../reports/late 2026-10.xlsx')";
    let kinds = duckdb(&place, &format!("{load}{kinds}"));
    assert!(kinds.starts_with("DOUBLE,VARCHAR,DATE,VARCHAR,DOUBLE,"), "{kinds}");
    let note = fs::read_to_string(place.results().join("late.json")).unwrap();
    assert!(note.contains("reports/late 2026-10.xlsx"), "{note}");
}

#[test]
fn never_writes_over_what_a_person_did() {
    let place = Place::new("person");
    let (runner, mut plan) = (place.open(), saving(&place, "reports/late-{month}.csv"));
    let at = |name: &str| place.at.join("project/reports").join(name);
    let read = |name: &str| fs::read_to_string(at(name)).unwrap();
    // One that no run wrote.
    place.write("reports/late-2026-10.csv", "mine");
    let moved = |outcome: step_run::Outcome| {
        assert!(outcome.ok, "{outcome:?}");
        outcome.saved[0].moved.clone()
    };
    assert_eq!(moved(runner.run(&plan)).as_deref(), Some("reports/late-2026-10 (2).csv"));
    assert_eq!(read("late-2026-10 (2).csv"), "mine");
    assert_eq!(read("late-2026-10.csv").replace("\r", ""), "member,days\nBo,20\nCy,40\n");
    // The same again changes nothing, and new rows take the place of what a run wrote.
    let written = fs::metadata(at("late-2026-10.csv")).unwrap().modified().unwrap();
    assert_eq!(moved(runner.run(&plan)), None);
    assert_eq!(fs::metadata(at("late-2026-10.csv")).unwrap().modified().unwrap(), written);
    plan.steps[2].sql = "select * from days where days > 30".into();
    assert_eq!(moved(runner.run(&plan)), None);
    assert_eq!(read("late-2026-10.csv").lines().count(), 2);
    // Another month leaves this one, and going back knows it again.
    plan.settings[0].sql = "'2026-11'".into();
    assert_eq!(moved(runner.run(&plan)), None);
    plan.settings[0].sql = "'2026-10'".into();
    assert_eq!(moved(runner.run(&plan)), None);
    // Edited, also when the rows are the same.
    fs::write(at("late-2026-10.csv"), "edited").unwrap();
    assert_eq!(moved(runner.run(&plan)).as_deref(), Some("reports/late-2026-10 (3).csv"));
    assert_eq!(read("late-2026-10 (3).csv"), "edited");
    // Without the store, the note still knows what a run wrote.
    drop(runner);
    fs::remove_dir_all(place.at.join("store")).unwrap();
    assert_eq!(moved(place.open().run(&plan)), None);
    // Nothing is taken away, also when the step saves nothing any more.
    plan.steps[2].save = None;
    assert!(place.open_with(|options| options.only_these = true).run(&plan).ok);
    assert_eq!(fs::read_dir(place.at.join("project/reports")).unwrap().count(), 4);
}

/// The program ended after a person's file was moved aside and a new one took its place.
#[test]
fn moves_a_file_aside_only_once() {
    let place = Place::new("aside");
    let plan = saving(&place, "late.csv");
    assert!(place.open().run(&plan).ok);
    place.write("late (2).csv", "mine");
    let moves = r#"[["file:late.csv","file:late (2).csv"],[".new-1/saved 0.csv","file:late.csv"]]"#;
    fs::write(place.results().join(".handing-over.json"), moves).unwrap();
    let runner = place.open();
    assert!(!place.results().join(".handing-over.json").exists());
    assert_eq!(fs::read_to_string(place.at.join("project/late (2).csv")).unwrap(), "mine");
    let saved = runner.run(&plan).saved;
    assert_eq!((saved.len(), &saved[0].moved), (1, &None));
}

#[test]
fn refuses_to_save_where_it_cannot() {
    let place = Place::new("where");
    let runner = place.open();
    let paths = [
        ("../out.csv", "leads out"),
        ("loans.csv", "a step reads"),
        ("LOANS.csv", "a step reads"),
        ("results/late.csv", "kept for the program"),
        ("late.txt", "has to end in"),
        ("late {year}.csv", "no setting year"),
        ("reports/nul.csv", "Windows"),
        ("a:b.csv", "every computer"),
        ("/tmp/late.csv", "every computer"),
    ];
    for (path, why) in paths {
        let plan = saving(&place, path);
        let outcome = runner.run(&plan);
        let error = outcome.error.unwrap_or_else(|| panic!("{path}"));
        assert_eq!((error.step.as_str(), outcome.ran.len()), ("late", 0));
        assert!(error.message.contains(why), "{path}: {error}");
        let refused = runner.states(&plan).unwrap()[2].refused.clone();
        assert!(refused.unwrap().contains(why));
    }
    let mut plan = saving(&place, "reports/{month}.csv");
    plan.settings[0].sql = "'../../10'".into();
    assert!(runner.run(&plan).error.unwrap().message.contains("cannot be a part"));
    // Two steps, one file.
    let mut plan = two_results(&place);
    plan.steps[2].save = Some("one.csv".into());
    plan.steps[4].save = Some("One.csv".into());
    let states = runner.states(&plan).unwrap();
    assert!(states[2].refused.is_some() && states[4].refused.is_some(), "{states:?}");
    assert!(!runner.run(&plan).ok);
}

#[test]
fn says_what_a_sheet_cannot_hold() {
    let place = Place::new("sheet");
    let (runner, mut plan) = (place.open(), saving(&place, "late.xlsx"));
    plan.steps[2].sql = "select range as n from range(1048576)".into();
    let error = runner.run(&plan).error.unwrap();
    assert!(error.message.contains("1048576"), "{error}");
    plan.steps[2].sql = "select repeat('a', 40000) as words".into();
    assert_eq!(runner.run(&plan).error.unwrap().column.as_deref(), Some("words"));
    // Nothing was handed over, and nothing is left lying around.
    assert_eq!(fs::read_dir(place.results()).unwrap().count(), 0);
    plan.steps[2].sql = "select 1 as n where false".into();
    assert!(runner.run(&plan).ok);
}

/// Queries of one file share a folder and a store.
#[test]
fn single_queries_keep_each_others_results() {
    let place = Place::new("single");
    let runner = place.open();
    for (name, sql) in [("weekly_orders", "select 1 as n"), ("monthly", "select 2 as n")] {
        let outcome = runner.run(&Plan::single(name, sql));
        assert_eq!(outcome.results.len(), 1, "{outcome:?}");
    }
    assert_eq!(duckdb(&place, "select n from 'weekly-orders.parquet'"), "1");
    assert_eq!(duckdb(&place, "select n from 'monthly.parquet'"), "2");
}

#[test]
fn asks_duckdb_which_files_an_unclear_path_reads() {
    let place = Place::new("unclear");
    let runner = place.open();
    place.write("in/a.csv", "n\n1\n");
    place.write("in/b.csv", "n\n2\n");
    let mut read = step("x", "from read_csv(concat('in/', '*.csv'))", &[], &[]);
    read.reads_unclear = true;
    read.result = true;
    let plan = plan(vec![read]);
    assert_eq!(runner.run(&plan).results[0].rows, 2);
    assert_eq!(ask(&runner, &plan, "x").state, State::Ready);
    place.write("in/b.csv", "n\n2\n3\n");
    assert_eq!(runner.states(&plan).unwrap()[0].state, State::Old);
    assert_eq!(ask(&runner, &plan, "x").count, Some(3));
    // A run looks for new files too.
    place.write("in/c.csv", "n\n4\n");
    assert_eq!(runner.run(&plan).results[0].rows, 4);
    let note = fs::read_to_string(place.results().join("x.json")).unwrap();
    assert!(note.contains("in/c.csv"), "{note}");
}

#[test]
fn a_pattern_follows_its_files() {
    let place = Place::new("pattern");
    let runner = place.open();
    place.write("in/a.csv", "n\n1\n");
    let plan = plan(vec![step("x", "from read_csv('in/*.csv')", &[], &["in/*.csv"])]);
    assert_eq!(ask(&runner, &plan, "x").count, Some(1));
    place.write("in/b.csv", "n\n2\n");
    assert_eq!(runner.states(&plan).unwrap()[0].state, State::Old);
    assert_eq!(ask(&runner, &plan, "x").count, Some(2));
}

#[test]
fn gets_the_project_and_nothing_else() {
    let place = Place::new("limits");
    let runner = place.open();
    fs::write(place.at.join("secret.csv"), "n\n1\n").unwrap();
    place.write("own.csv", "n\n1\n");
    let outside = place.at.join("secret.csv");
    let whole = format!("from read_text('{}')", outside.display());
    for sql in [
        "from read_csv('../secret.csv')",
        whole.as_str(),
        "from read_csv('https://example.com/x.csv')",
        "select getenv('PATH')",
        "select 1; copy (select 1) to 'own.csv'",
        "select 1;\n.shell touch own.txt",
        "copy (select 1) to 'own.csv'",
        "select 'never ends",
    ] {
        let plan = plan(vec![step("x", sql, &[], &[])]);
        let answer = runner.ask(&plan, "x", 0, 10, LONG).unwrap();
        assert_eq!(answer.state, State::Failed, "{sql}: {answer:?}");
    }
    assert_eq!(fs::read_to_string(place.at.join("project/own.csv")).unwrap(), "n\n1\n");
    assert!(!place.at.join("project/own.txt").exists());
}

#[test]
fn gives_odd_values_and_names_back_exactly() {
    let place = Place::new("odd");
    let runner = place.open();
    let sql = "select 'é \"q\"\n' as \"a \"\"b\"\"\", null as n, '' as e, \
               12345678901234567890::hugeint as h, 1.10::decimal(9,2) as d, 0 as rowid";
    let pivot = "pivot (select * from (values ('x', 1), ('y', 2)) t(k, v)) on k using sum(v)";
    let plan = plan(vec![
        step("My \"step", sql, &[], &[]),
        step("wide", pivot, &[], &[]),
        step("wider", "select * from wide", &["wide"], &[]),
        step("empty", "select 1 as a where false", &[], &[]),
        step("select", "from \"My \"\"step\"", &["My \"step"], &[]),
    ]);
    let answer = ask(&runner, &plan, "select");
    assert_eq!(cells(&answer), [["é \"q\"\n", "-", "", "12345678901234567890", "1.10", "0"]]);
    assert_eq!(answer.columns[0].name, "a \"b\"");
    assert_eq!(runner.columns(&plan, "wide").unwrap(), None);
    assert_eq!(cells(&ask(&runner, &plan, "wider")), [["1", "2"]]);
    let empty = ask(&runner, &plan, "empty");
    assert_eq!((empty.count, empty.columns.len()), (Some(0), 1));
}

#[test]
fn says_the_columns_before_a_step_ran() {
    let place = Place::new("columns");
    let (runner, mut plan) = (place.open(), loans(&place));
    let kinds = |runner: &Runner, plan: &Plan| -> Vec<String> {
        let columns = runner.columns(plan, "late").unwrap().unwrap();
        columns.into_iter().map(|c| format!("{} {}", c.name, c.kind)).collect()
    };
    assert_eq!(kinds(&runner, &plan), ["member VARCHAR", "days INTEGER"]);
    ask(&runner, &plan, "days");
    plan.steps[2].sql = "select member, days * 1.5 as fee from days".into();
    assert_eq!(kinds(&runner, &plan), ["member VARCHAR", "fee DECIMAL(12,1)"]);
    plan.steps[2].sql = "select nights from days".into();
    let error = runner.columns(&plan, "late").unwrap_err();
    assert_eq!((error.step.as_str(), error.column.as_deref()), ("late", Some("nights")));
    assert_eq!(error.at, Some(7));
}

#[test]
fn a_later_question_stops_the_earlier_one() {
    let place = Place::new("stop");
    let runner = place.open();
    let slow = "select count(*) as n from range(90000000000) t(i) where i % 7 = 3";
    let mut plan = plan(vec![step("x", slow, &[], &[]), step("y", "select 5 as n", &[], &[])]);
    let first = runner.ask(&plan, "x", 0, 10, Duration::from_millis(300)).unwrap();
    assert_eq!(first.state, State::Running);
    assert_eq!(runner.states(&plan).unwrap()[0].state, State::Running);
    let started = Instant::now();
    plan.steps[0].sql = "select 7 as n".into();
    assert_eq!(cells(&ask(&runner, &plan, "x")), [["7"]]);
    // By itself the earlier query takes minutes, and starting DuckDB anew takes seconds on a busy computer.
    assert!(started.elapsed() < Duration::from_secs(30));

    // A run can be stopped as well, and keeps what was handed over.
    plan.steps[0].sql = slow.into();
    plan.steps[0].result = true;
    let running = {
        let (runner, plan) = (runner.clone(), plan.clone());
        std::thread::spawn(move || runner.run(&plan))
    };
    std::thread::sleep(Duration::from_millis(400));
    runner.stop();
    let outcome = running.join().unwrap();
    assert!(outcome.stopped && !outcome.ok && outcome.error.is_none(), "{outcome:?}");
}

#[test]
fn does_not_start_over_what_is_still_needed() {
    let place = Place::new("keep");
    let runner = place.open();
    let slow = "select count(*) as n from range(1200000000) t(i) where i % 7 = 3";
    let mut plan =
        plan(vec![step("x", slow, &[], &[]), step("y", "select n + 1 as n from x", &["x"], &[])]);
    runner.ask(&plan, "y", 0, 10, Duration::from_millis(200)).unwrap();
    let mut answer = None;
    for i in 0..400 {
        // Someone keeps typing in y while x is under way.
        plan.steps[1].sql = format!("select n + {} as n from x", i.min(20));
        let now = runner.ask(&plan, "y", 0, 10, Duration::from_millis(100)).unwrap();
        if now.state == State::Ready {
            answer = Some(now);
            break;
        }
    }
    assert!(answer.is_some());
}

#[test]
fn finishes_what_another_program_was_handing_over() {
    let place = Place::new("crash");
    let plan = loans(&place);
    assert!(place.open().run(&plan).ok);
    let results = place.results();
    fs::create_dir_all(results.join(".new-1")).unwrap();
    for file in ["late.parquet", "late.json"] {
        fs::rename(results.join(file), results.join(".new-1").join(file)).unwrap();
    }
    let moves = r#"[[".new-1/late.parquet","late.parquet"],[".new-1/late.json","late.json"]]"#;
    fs::write(results.join(".handing-over.json"), moves).unwrap();
    assert_eq!(place.open().results(&plan).unwrap()[0].state, ResultState::Ready);
    assert_eq!(fs::read_dir(&results).unwrap().count(), 2);
}

#[test]
fn earlier_rows_make_room() {
    let place = Place::new("room");
    let (runner, mut plan) = (place.open(), loans(&place));
    let rows = || fs::read_dir(place.at.join("store/rows")).unwrap().count();
    ask(&runner, &plan, "late");
    let before = rows();
    drop(runner);
    let runner = place.open_with(|options| options.keep = 0);
    for days in 0..5 {
        plan.steps[2].sql = format!("select * from days where days > {days}");
        assert_eq!(ask(&runner, &plan, "late").state, State::Ready);
    }
    assert_eq!(rows(), before);
}

#[test]
fn makes_rows_again_that_cannot_be_read() {
    let place = Place::new("broken");
    let (runner, plan) = (place.open(), loans(&place));
    ask(&runner, &plan, "days");
    drop(runner);
    for entry in fs::read_dir(place.at.join("store/rows")).unwrap().flatten() {
        if entry.path().extension().is_some_and(|e| e == "duckdb") {
            fs::write(entry.path(), "half").unwrap();
        }
    }
    let runner = place.open();
    assert_eq!(cells(&ask(&runner, &plan, "late")), [["Bo", "20"], ["Cy", "40"]]);
}

/// Far more rows than DuckDB may hold in memory.
#[test]
fn works_on_more_than_fits_in_memory() {
    use std::fmt::Write;
    let place = Place::new("memory");
    let mut text = String::from("n,words\n");
    for n in 0..1_500_000u64 {
        writeln!(text, "{},{:x}{:x}", n * 7919 % 1_500_000, n * 104_729, n * 1_299_709).unwrap();
    }
    place.write("much.csv", &text);
    let runner = place.open_with(|options| options.memory = Some("60MB".into()));
    let mut sorted = step("sorted", "select distinct * from much order by n::int", &["much"], &[]);
    sorted.result = true;
    let plan = plan(vec![
        step("much", "from read_csv('much.csv', all_varchar = true)", &[], &["much.csv"]),
        sorted,
    ]);
    let outcome = runner.run(&plan);
    assert!(outcome.ok, "{outcome:?}");
    let last = runner.ask(&plan, "sorted", 1_499_999, 10, LONG).unwrap();
    assert_eq!((last.count, last.rows[0][0].as_deref()), (Some(1_500_000), Some("1499999")));
}

/// Two results, of which the second cannot be replaced.
fn two_results(place: &Place) -> Plan {
    let mut plan = loans(place);
    let mut names = step("names", "select member from days", &["days"], &[]);
    names.result = true;
    plan.steps.push(names);
    plan
}

#[cfg(windows)]
#[test]
fn says_which_result_another_program_has_open() {
    use std::os::windows::fs::OpenOptionsExt;
    let place = Place::new("open");
    let (runner, plan) = (place.open(), two_results(&place));
    assert!(runner.run(&plan).ok);
    let read = |name: &str| fs::read(place.results().join(name)).unwrap();
    let before = [read("late.parquet"), read("late.json"), read("names.parquet")];
    let open = place.results().join("names.parquet");
    let open = fs::OpenOptions::new().read(true).share_mode(1).open(open).unwrap();
    place.write("loans.csv", "member,days\nDi,50\n");
    let error = runner.run(&plan).error.unwrap();
    assert!(error.message.contains("names.parquet"), "{error}");
    assert!(error.message.contains("Another program may have it open"), "{error}");
    assert_eq!([read("late.parquet"), read("late.json"), read("names.parquet")], before);
    assert_eq!(fs::read_dir(place.results()).unwrap().count(), 4);
    drop(open);
    let results = runner.run(&plan).results;
    assert_eq!(results.iter().map(|r| r.rows).collect::<Vec<_>>(), [1, 1]);
}

#[test]
fn finishes_a_hand_over_that_was_blocked_halfway() {
    let place = Place::new("blocked");
    let (runner, plan) = (place.open(), two_results(&place));
    assert!(runner.run(&plan).ok);
    // A folder in its place cannot be replaced on any system.
    let blocked = place.results().join("names.parquet");
    fs::remove_file(&blocked).unwrap();
    fs::create_dir_all(blocked.join("in the way")).unwrap();
    place.write("loans.csv", "member,days\nDi,50\n");
    let error = runner.run(&plan).error.unwrap();
    assert!(error.message.contains("The result names.parquet could not be replaced"), "{error}");
    fs::remove_dir_all(&blocked).unwrap();
    // The next program finds the new files where the list says they are.
    drop(runner);
    let runner = place.open();
    let results = runner.results(&plan).unwrap();
    assert!(results.iter().all(|r| r.state == ResultState::Ready && r.rows == 1), "{results:?}");
    assert_eq!(fs::read_dir(place.results()).unwrap().count(), 4);
}

/// Sales by shop, from a file with a line that stands there twice.
fn shops(place: &Place) -> Plan {
    place.write(
        "sales.csv",
        "id,shop,amount\n1,Mill,10.50\n2,Mill,4.00\n2,Mill,4.00\n3,Square,7.25\n4,Quay,1.00\n",
    );
    let mut net = step(
        "net",
        "select shop, sum(amount) as net, count(*) as lines from sales group by shop order by shop",
        &["sales"],
        &[],
    );
    net.result = true;
    let mut check = step("no_minus", "from sales where amount < 0", &["sales"], &[]);
    check.must_be_empty = true;
    let read = "select id, shop, amount::decimal(18, 2) as amount from read_csv('sales.csv', all_varchar = true)";
    plan(vec![step("sales", read, &[], &["sales.csv"]), net, check])
}

fn compare(runner: &Arc<Runner>, was: &Plan, now: &Plan) -> step_run::Comparison {
    runner.compare("s1", was, now, &[], LONG).unwrap()
}

#[test]
fn says_what_a_change_would_move() {
    let place = Place::new("moves");
    let (runner, was) = (place.open(), shops(&place));
    assert!(runner.run(&was).ok);
    let result = || fs::read(place.results().join("net.json")).unwrap();
    let before = result();
    let mut now = was.clone();
    now.steps[0].sql = now.steps[0].sql.replace("select id", "select distinct id");
    let found = compare(&runner, &was, &now);
    assert_eq!(found.state, State::Ready);
    let names: Vec<&str> = found.steps.iter().map(|s| s.step.as_str()).collect();
    assert_eq!(names, ["sales", "net", "no_minus"]);
    let (sales, net, check) = (&found.steps[0], &found.steps[1], &found.steps[2]);
    // `id` is not in one row only before the change, so whole rows are compared.
    assert_eq!((sales.was, sales.now, sales.removed, sales.added), (Some(5), Some(4), 1, 0));
    assert!(sales.matched_by.is_empty());
    assert_eq!((net.changed, net.added, net.removed), (1, 0, 0));
    assert_eq!(net.matched_by, ["shop"]);
    let text = |all: &[&str]| Some(all.iter().map(|v| Some(v.to_string())).collect::<Vec<_>>());
    assert_eq!(net.rows[0].was, text(&["Mill", "18.50", "3"]));
    assert_eq!(net.rows[0].now, text(&["Mill", "14.50", "2"]));
    assert_eq!(net.rows[0].changed, [1, 2]);
    let total = &net.totals[0];
    assert_eq!(
        (total.column.as_str(), total.was.as_deref(), total.now.as_deref()),
        ("net", Some("26.75"), Some("22.75"))
    );
    assert!(check.check && !check.moves);
    // Nothing else noticed.
    assert_eq!(result(), before);
    assert_eq!(ask(&runner, &was, "net").state, State::Ready);
    assert_eq!(runner.states(&now).unwrap()[1].state, State::Ready, "its rows are there already");
    assert!(runner.states(&was).unwrap().iter().all(|s| s.state == State::Ready));
    // A file that changes is noticed under the same name.
    place.write("sales.csv", "id,shop,amount\n1,Mill,1\n1,Mill,1\n1,Mill,1\n");
    assert_eq!(compare(&runner, &was, &now).steps[0].was, Some(3));
}

#[test]
fn compares_with_a_plan_that_fails() {
    let place = Place::new("repairs");
    let (runner, now) = (place.open(), shops(&place));
    let mut was = now.clone();
    was.steps[1].sql = "select shop, sum(total) as net from sales group by shop".into();
    let found = compare(&runner, &was, &now);
    assert_eq!(found.state, State::Failed);
    assert!(found.now_error.is_none());
    let net = &found.steps[0];
    assert_eq!((net.step.as_str(), net.was, net.now), ("net", None, Some(3)));
    assert_eq!(net.was_error.as_ref().unwrap().column.as_deref(), Some("total"));
    // The other way round, and a check that fails now.
    let mut bad = now.clone();
    bad.steps[2].sql = "from sales where amount < 5".into();
    let found = compare(&runner, &now, &bad);
    let check = &found.steps[0];
    assert_eq!((found.steps.len(), check.check, check.was, check.now), (1, true, Some(0), Some(3)));
    assert_eq!(check.added, 3);
}

#[test]
fn follows_new_names_and_columns() {
    let place = Place::new("names");
    let (runner, was) = (place.open(), shops(&place));
    let mut now = was.clone();
    now.steps[1].name = "net_by_shop".into();
    let renamed = [("net".to_string(), "net_by_shop".to_string())];
    let same = runner.compare("s1", &was, &now, &renamed, LONG).unwrap();
    assert_eq!(same.steps, []);
    now.steps[1].sql =
        "select shop, sum(amount)::double as net, 1 as one from sales group by shop".into();
    let found = runner.compare("s1", &was, &now, &renamed, LONG).unwrap();
    let net = &found.steps[0];
    assert_eq!((net.step.as_str(), net.named_before.as_deref()), ("net_by_shop", Some("net")));
    assert_eq!((&net.new_columns, &net.gone_columns), (&vec!["one".into()], &vec!["lines".into()]));
    // The same numbers of another type are the same.
    assert_eq!((net.changed + net.added + net.removed, net.moves), (0, true));
    // Steps that come and go.
    now.steps.push(step("more", "from net_by_shop", &["net_by_shop"], &[]));
    now.steps.remove(2);
    let found = runner.compare("s1", &was, &now, &renamed, LONG).unwrap();
    let steps: Vec<_> = found.steps.iter().map(|s| (s.step.as_str(), s.was, s.now)).collect();
    assert_eq!(
        steps,
        [("net_by_shop", Some(3), Some(3)), ("more", None, Some(3)), ("no_minus", Some(0), None)]
    );
}

/// Another change under the same name stops the work for the earlier one, and what `ask` shows is not held up.
#[test]
fn a_newer_comparison_stops_the_older() {
    let place = Place::new("newer");
    let (runner, was) = (place.open(), shops(&place));
    ask(&runner, &was, "net");
    let mut slow = was.clone();
    slow.steps[1].sql = format!(
        "select sum(hash(a.range + b.range)) as net from range(1000000) a, range(100000) b --{}",
        1
    );
    let found = runner.compare("s1", &was, &slow, &[], Duration::from_millis(300)).unwrap();
    assert_eq!(found.state, State::Running);
    let asked = Instant::now();
    let mut other = was.clone();
    other.steps[0].sql.push_str(" where shop <> 'Quay'");
    assert_eq!(ask(&runner, &other, "net").count, Some(2));
    assert_eq!(compare(&runner, &was, &other).steps[1].removed, 1);
    assert!(asked.elapsed() < Duration::from_secs(20), "{:?}", asked.elapsed());
}
