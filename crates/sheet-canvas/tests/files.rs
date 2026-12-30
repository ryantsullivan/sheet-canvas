//! What the page of all files hears of a workbook, and what it does with one.

use std::sync::Arc;

use canvas_engine::serde_json::Value;
use canvas_engine::{Engine, EngineConfig, Fonts, Module};
use sheet_canvas::SheetModule;

fn desk() -> (Arc<Engine>, Arc<SheetModule>, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let mut config = EngineConfig::from_env("sheet-canvas", "0.0.0", "test", 0);
    config.root = dir.path().to_path_buf();
    config.state_dir = dir.path().join(".sheet-canvas");
    let module = Arc::new(SheetModule::new(&config));
    let engine = Engine::new(config, vec![module.clone()], Fonts::default()).unwrap();
    (engine, module, dir)
}

#[tokio::test(flavor = "multi_thread")]
async fn workbooks_are_made_renamed_and_copied_without_claude() {
    let (engine, module, dir) = desk();
    let files = module.files().unwrap();
    let path = files.begin(&engine, "Q3: plan").await.unwrap();
    assert_eq!(path, "q3-plan.sheet");
    assert_eq!(files.begin(&engine, "Q3 plan").await.unwrap(), "q3-plan-2.sheet");
    let about = files.about(&engine, &path).unwrap();
    assert_eq!((about.title.as_str(), about.size.as_deref()), ("Q3: plan", Some("1 sheet")));

    // The title can be left out.
    let untitled = files.begin(&engine, "").await.unwrap();
    assert_eq!(untitled, "untitled-workbook.sheet");
    assert_eq!(files.about(&engine, &untitled).unwrap().title, "Untitled workbook");

    files.rename(&engine, &path, "Q4 plan").await.unwrap();
    let book = dir.path().join(&path).join("workbook.json");
    let saved: Value =
        canvas_engine::serde_json::from_slice(&std::fs::read(&book).unwrap()).unwrap();
    assert_eq!(saved["name"], "Q4 plan");

    std::fs::create_dir(dir.path().join("team")).unwrap();
    std::fs::rename(dir.path().join("q3-plan-2.sheet"), dir.path().join("team/b.sheet")).unwrap();
    let copy = files.copy(&engine, "team/b.sheet", "Plan copy").await.unwrap();
    assert_eq!(copy, "team/plan-copy.sheet");
    assert_eq!(files.about(&engine, &copy).unwrap().title, "Plan copy");
    std::fs::write(
        dir.path().join("team/b.sheet/workbook.json"),
        r#"{"version": 1, "sheets": [{"id": "sheet1"}]}"#,
    )
    .unwrap();
    let unnamed = files.copy(&engine, "team/b.sheet", "copy").await.unwrap();
    assert_eq!(files.about(&engine, &unnamed).unwrap().title, "b copy");
    // Nothing is in it that a picture could show.
    assert_eq!(files.cover(&engine, &copy, false).await.unwrap(), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_damaged_workbook_says_why_and_how_claude_can_help() {
    let (engine, module, dir) = desk();
    let files = module.files().unwrap();
    assert!(files.about(&engine, "gone.sheet").is_none());
    std::fs::create_dir(dir.path().join("a.sheet")).unwrap();
    std::fs::write(dir.path().join("a.sheet/workbook.json"), "{").unwrap();
    let about = files.about(&engine, "a.sheet").unwrap();
    assert_eq!(about.problem.as_deref(), Some("Its file workbook.json is damaged."));
    assert!(
        about.ask.unwrap().starts_with("Please repair the workbook `a.sheet`. The canvas says: ")
    );
    let why = files.rename(&engine, "a.sheet", "B").await.unwrap_err();
    assert!(why.0.starts_with("The workbook was not renamed. "), "{}", why.0);
    assert_eq!(std::fs::read_to_string(dir.path().join("a.sheet/workbook.json")).unwrap(), "{");
}

#[tokio::test(flavor = "multi_thread")]
async fn what_a_workbook_says_waits_and_links_to_is_found() {
    let (engine, module, dir) = desk();
    let files = module.files().unwrap();
    let book = dir.path().join("plans/a.sheet");
    let write = |file: &str, text: &str| {
        let path = book.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write(
        "workbook.json",
        r#"{"version": 1, "sheets": [{"id": "costs"}, {"id": "old", "hidden": true}]}"#,
    );
    write(
        "sheets/costs.cells",
        "# sheet: Unit costs\nB2 \"Harbor rent\"\nC2 1150  fmt:currency0\nD2 =C2*2  fmt:currency0\n\
         A9 \"Notes\"  link:https://hub.example/k/doc/?doc=doc:notes/rent.md\n\
         A10 =HYPERLINK(\"https://hub.example/k/doc/?doc=doc:notes/tax.md\",\"Tax\")\n\
         A11 md\"See [plan](https://hub.example/k/doc/?doc=doc:notes/plan.md)\"\n",
    );
    write("sheets/old.cells", "# sheet: Old\nA1 \"Secret\"\n");
    let found = files.passages(&engine, "plans/a.sheet").unwrap();
    let found: Vec<_> =
        found.iter().map(|one| (&one.place.at[..], &one.place.words[..], &one.text[..])).collect();
    assert_eq!(
        found,
        [
            ("'Unit costs'!B2:D2", "Unit costs, row 2", "Harbor rent\t$1,150\t$2,300"),
            ("'Unit costs'!A9", "Unit costs, A9", "Notes"),
            ("'Unit costs'!A10", "Unit costs, A10", "Tax"),
            ("'Unit costs'!A11", "Unit costs, A11", "See plan"),
        ]
    );
    let uses = files.uses(&engine, "plans/a.sheet").unwrap();
    let paths: Vec<_> = uses.iter().map(|one| &one.path[..]).collect();
    assert_eq!(paths, ["notes/rent.md", "notes/tax.md", "notes/plan.md"]);
    assert_eq!(uses[0].place.as_ref().unwrap().at, "'Unit costs'!A9");

    assert!(files.reads(&engine, "plans/a.sheet").is_empty());
    write(
        "data/rides.json",
        r#"{"version": 1, "name": "Rides", "source": {"path": "./data/rides.csv", "format": "csv"},
            "columns": [{"name": "Rides", "type": "number"}]}"#,
    );
    // So a change of that file alone brings new passages.
    let reads = files.reads(&engine, "plans/a.sheet");
    assert_eq!(reads, [std::path::PathBuf::from("./data/rides.csv")]);

    // One outside the project, or the project itself, is not looked at.
    for (n, path) in ["/", "", ".", "../other"].iter().enumerate() {
        let source = format!(r#"{{"version": 1, "source": {{"path": "{path}"}}}}"#);
        write(&format!("data/x{n}.json"), &source);
    }
    assert_eq!(files.reads(&engine, "plans/a.sheet").len(), 1);

    let waiting = || files.about(&engine, "plans/a.sheet").unwrap().waiting;
    assert!(waiting().is_none());
    write("suggestions/s-1.json", "{}");
    let thread = |last: &str| {
        format!(
            r#"{{"version": 1, "status": "open", "anchors": [], "comments": [{{"id": "c-1",
            "author": {{"kind": "{last}", "name": "Sam"}}, "body": "Yes", "createdAt": "2026-12-22T09:30:00Z"}}]}}"#
        )
    };
    write("comments/t-1.json", &thread("claude"));
    write("comments/t-2.json", &thread("person"));
    assert_eq!((waiting().suggestions, waiting().answers), (1, 1));
}
