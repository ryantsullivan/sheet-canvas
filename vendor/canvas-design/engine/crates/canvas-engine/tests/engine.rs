mod support;

use std::time::Duration;

use canvas_engine::yrs::{GetString, Text, Transact};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

async fn mcp_roundtrip(
    engine: std::sync::Arc<canvas_engine::Engine>,
    messages: &[Value],
) -> Vec<Value> {
    let (client, server) = tokio::io::duplex(1 << 16);
    let (server_read, server_write) = tokio::io::split(server);
    let task = tokio::spawn(canvas_engine::mcp::serve(engine, server_read, server_write));
    let (client_read, mut client_write) = tokio::io::split(client);
    for m in messages {
        let mut line = serde_json::to_vec(m).unwrap();
        line.push(b'\n');
        client_write.write_all(&line).await.unwrap();
    }
    let expected = messages.iter().filter(|m| m.get("id").is_some()).count();
    let mut lines = BufReader::new(client_read).lines();
    let mut out: Vec<Value> = Vec::new();
    while out.len() < expected {
        let line = tokio::time::timeout(Duration::from_secs(5), lines.next_line())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        out.push(serde_json::from_str(&line).unwrap());
    }
    drop(client_write);
    let _ = tokio::time::timeout(Duration::from_secs(2), task).await;
    out.sort_by_key(|v| v["id"].as_i64().unwrap_or(0));
    out
}

#[tokio::test]
async fn a_cancelled_call_that_only_reads_ends_without_an_answer() {
    let root = support::temp_dir("cancel");
    std::fs::write(root.join("a.note"), "hello").unwrap();
    let engine = support::engine(&root, &["note"]);
    let call = |id: Value, name: &str| {
        let args = json!({"path": "a.note"});
        json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":name,"arguments":args}})
    };
    let cancel = |id: Value| json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":id}});
    let messages = [
        call(json!("one"), "note_wait"),
        cancel(json!("one")),
        // One that is unknown or has ended is passed over.
        cancel(json!(7)),
        call(json!(2), "note_read"),
    ];
    let input: String = messages.iter().map(|m| format!("{m}\n")).collect();
    let (mut answers, output) = tokio::io::duplex(1 << 16);
    // It waits for every call before it returns.
    let served = canvas_engine::mcp::serve(engine, std::io::Cursor::new(input), output);
    tokio::time::timeout(Duration::from_secs(5), served).await.unwrap().unwrap();
    let mut text = String::new();
    answers.read_to_string(&mut text).await.unwrap();
    let ids: Vec<Value> = text
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap()["id"].clone())
        .collect();
    assert_eq!(ids, [json!(2)]);
}

#[tokio::test]
async fn mcp_lists_and_calls_tools() {
    let root = support::temp_dir("mcp");
    std::fs::write(root.join("a.note"), "hello").unwrap();
    let engine = support::engine(&root, &["note"]);
    let replies = mcp_roundtrip(
        engine,
        &[
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"note_read","arguments":{"path":"a.note"}}}),
            json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"nope"}}),
            json!({"jsonrpc":"2.0","id":5,"method":"bogus"}),
            json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"note_read","arguments":{}}}),
        ],
    )
    .await;
    assert_eq!(replies[0]["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(replies[1]["result"]["tools"][0]["name"], "note_read");
    let tools = &replies[1]["result"]["tools"];
    assert_eq!(tools[0]["title"], "Read a note");
    assert_eq!(tools[0]["annotations"], json!({"readOnlyHint": true, "openWorldHint": false}));
    assert_eq!(tools[1]["annotations"], json!({"readOnlyHint": false}));
    assert_eq!(tools[1].get("title"), None);
    assert_eq!(replies[2]["result"]["structuredContent"]["text"], "hello");
    assert_eq!(replies[3]["result"]["isError"], true);
    assert_eq!(replies[4]["error"]["code"], -32601);
    assert_eq!(replies[5]["result"]["isError"], true);
}

#[tokio::test]
async fn edits_autosave_and_disk_edits_merge() {
    let root = support::temp_dir("save");
    std::fs::write(root.join("b.note"), "one").unwrap();
    let engine = support::engine(&root, &["note"]);
    let live = engine.docs.open("note:b.note").await.unwrap();
    {
        let body = live.doc().get_or_insert_text("body");
        let mut txn = live.doc().transact_mut();
        body.insert(&mut txn, 3, " two");
    }
    // A busy machine with a slow disk can take a while to save.
    for _ in 0..100 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        if live.save_count() > 0 {
            break;
        }
    }
    assert_eq!(std::fs::read_to_string(root.join("b.note")).unwrap(), "one two");
    assert_eq!(live.save_count(), 1);

    // A change made on disk merges in, and is not saved back again.
    std::fs::write(root.join("b.note"), "from disk").unwrap();
    let mut text = String::new();
    for _ in 0..40 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        text = live.doc().get_or_insert_text("body").get_string(&live.doc().transact());
        if text == "from disk" {
            break;
        }
    }
    assert_eq!(text, "from disk");
    tokio::time::sleep(canvas_engine::docs::SAVE_DELAY + Duration::from_millis(200)).await;
    assert_eq!(live.save_count(), 1, "a disk change is not written back");
}

#[tokio::test]
async fn steady_typing_is_saved_while_it_goes_on() {
    let root = support::temp_dir("steady");
    std::fs::write(root.join("b.note"), "").unwrap();
    let engine = support::engine(&root, &["note"]);
    let live = engine.docs.open("note:b.note").await.unwrap();
    let started = std::time::Instant::now();
    while started.elapsed() < canvas_engine::docs::SAVE_AT_LEAST + Duration::from_millis(600) {
        live.doc().get_or_insert_text("body").push(&mut live.doc().transact_mut(), "a");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let saved = std::fs::read_to_string(root.join("b.note")).unwrap();
    assert!(saved.len() > 20, "{} letters are in the file", saved.len());
}

#[tokio::test]
async fn bad_keys_and_unknown_kinds_are_refused() {
    let root = support::temp_dir("keys");
    let engine = support::engine(&root, &["note"]);
    assert!(engine.docs.open("no-kind").await.is_err());
    assert!(engine.docs.open("sheet:a.sheet").await.is_err());
    // Paths stay inside the project.
    for key in ["note:../outside.note", "note:/etc/passwd", "note:a/../../b.note", "note:a\\b"] {
        assert!(engine.docs.open(key).await.is_err(), "{key} should be refused");
    }
}

#[tokio::test]
async fn a_new_document_has_one_name() {
    let root = support::temp_dir("spelling");
    let engine = support::engine(&root, &["note"]);
    let (one, other) =
        tokio::join!(engine.docs.open("note:Plan.note"), engine.docs.open("note:plan.note"));
    // On Windows both are the same file.
    assert_eq!(one.is_ok() && other.is_ok(), !cfg!(windows));
    assert!(one.is_ok() || other.is_ok());
}

#[tokio::test]
async fn only_one_of_two_engines_claims_the_hub() {
    let root = support::temp_dir("claim");
    let info = |port| canvas_engine::hub::HubInfo {
        engine_version: canvas_engine::hub::ENGINE_VERSION.to_string(),
        embed_contract: canvas_engine::hub::EMBED_CONTRACT,
        pid: std::process::id(),
        started: None,
        port,
        token: "t".into(),
        secret: "s".into(),
    };
    // A file left by a stopped engine is replaced.
    let mut stale = info(1);
    stale.pid = u32::MAX - 1;
    canvas_engine::hub::write_hub(&root, &stale).unwrap();
    assert!(canvas_engine::hub::claim_hub(&root, &info(2)).unwrap());
    assert_eq!(canvas_engine::hub::read_hub(&root).unwrap().port, 2);
    // Many engines claiming at once: exactly one wins.
    let mut other = support::waiting_process();
    let root2 = support::temp_dir("claim-many");
    let wins = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let threads: Vec<_> = (0..8)
        .map(|i| {
            let (root2, wins) = (root2.clone(), wins.clone());
            let mut mine = info(100 + i);
            // Each thread stands for another live engine: a live pid that is not ours.
            mine.pid = other.id();
            std::thread::spawn(move || {
                if canvas_engine::hub::claim_hub(&root2, &mine).unwrap() {
                    wins.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                }
            })
        })
        .collect();
    for t in threads {
        t.join().unwrap();
    }
    assert_eq!(wins.load(std::sync::atomic::Ordering::SeqCst), 1);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(root.join(".canvas-engine/hub.json")).unwrap().permissions();
        assert_eq!(mode.mode() & 0o077, 0, "hub.json is readable by its owner only");
    }
    // A live engine's file is kept.
    let mut live = info(3);
    live.pid = other.id();
    canvas_engine::hub::write_hub(&root, &live).unwrap();
    assert!(!canvas_engine::hub::claim_hub(&root, &info(4)).unwrap());
    assert_eq!(canvas_engine::hub::read_hub(&root).unwrap().port, 3);
    other.kill().unwrap();
    other.wait().unwrap();
    assert!(canvas_engine::hub::claim_hub(&root, &info(4)).unwrap());
}

#[tokio::test]
async fn two_modules_cannot_share_a_kind() {
    let root = support::temp_dir("dupe");
    let mut config = canvas_engine::EngineConfig::from_env("t", "0", "0", 0);
    config.root = root.clone();
    let a = std::sync::Arc::new(support::Notes { kind: "note", root: root.clone() });
    let b = std::sync::Arc::new(support::Notes { kind: "note", root: root.clone() });
    assert!(canvas_engine::Engine::new(config, vec![a, b], canvas_engine::Fonts::new()).is_err());
}

#[tokio::test]
async fn embeds_of_a_missing_kind_draw_a_placeholder() {
    let root = support::temp_dir("embed");
    std::fs::write(root.join("c.note"), "inside").unwrap();
    let engine = support::engine(&root, &["note"]);
    let local = engine
        .embed(
            &canvas_engine::EmbedRef { kind: "note".into(), src: "c.note".into(), view: None },
            200.0,
            40.0,
        )
        .await;
    assert!(local.svg.contains("inside"));
    assert_eq!(local.live, vec!["note:c.note".to_string()]);
    let gone = canvas_engine::EmbedRef { kind: "note".into(), src: "d.note".into(), view: None };
    assert_eq!(
        engine.embed(&gone, 200.0, 40.0).await.problem.as_deref(),
        Some("d.note is not there any more. It may have been renamed, moved or deleted.")
    );
    let missing = engine
        .embed(
            &canvas_engine::EmbedRef {
                kind: "sheet".into(),
                src: "m.sheet".into(),
                view: Some("A1:B2".into()),
            },
            200.0,
            40.0,
        )
        .await;
    assert!(missing.svg.contains("Install the sheet canvas"));
    assert!(missing.live.is_empty());
}

fn body(live: &canvas_engine::LiveDoc) -> String {
    live.doc().get_or_insert_text("body").get_string(&live.doc().transact())
}

fn append(live: &canvas_engine::LiveDoc, text: &str) {
    let body = live.doc().get_or_insert_text("body");
    let mut txn = live.doc().transact_mut();
    let len = body.len(&txn);
    body.insert(&mut txn, len, text);
}

async fn wait_for_body(live: &canvas_engine::LiveDoc, text: &str) {
    for _ in 0..40 {
        if body(live) == text {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(body(live), text);
}

#[tokio::test]
async fn restoring_the_last_saved_version_on_disk_merges() {
    let root = support::temp_dir("restore");
    let path = root.join("r.note");
    std::fs::write(&path, "one").unwrap();
    let engine = support::engine(&root, &["note"]);
    let live = engine.docs.open("note:r.note").await.unwrap();
    append(&live, " two");
    engine.docs.flush("note:r.note").await.unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "one two");

    // Changed on disk, then put back to exactly what the engine last saved (a git checkout).
    std::fs::write(&path, "changed").unwrap();
    wait_for_body(&live, "changed").await;
    std::fs::write(&path, "one two").unwrap();
    wait_for_body(&live, "one two").await;

    // The same after the file was removed.
    std::fs::remove_file(&path).unwrap();
    wait_for_body(&live, "").await;
    std::fs::write(&path, "one two").unwrap();
    wait_for_body(&live, "one two").await;

    // The next save keeps the restored text.
    append(&live, " three");
    engine.docs.flush("note:r.note").await.unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "one two three");
}

/// Notes that cannot be merged while their file is away, as when a module asks for its main file.
struct NeededNotes(support::NotePersist, std::sync::Mutex<Vec<bool>>);

impl canvas_engine::Persist for NeededNotes {
    fn load(&self, key: &str, doc: &canvas_engine::yrs::Doc) -> anyhow::Result<()> {
        self.0.load(key, doc)
    }
    fn save(
        &self,
        key: &str,
        doc: &canvas_engine::yrs::Doc,
    ) -> anyhow::Result<Vec<std::path::PathBuf>> {
        self.0.save(key, doc)
    }
    fn watch_paths(&self, key: &str) -> Vec<std::path::PathBuf> {
        self.0.watch_paths(key)
    }
    fn merge_from_disk(
        &self,
        key: &str,
        doc: &canvas_engine::yrs::Doc,
        changed: &[std::path::PathBuf],
    ) -> anyhow::Result<()> {
        let is_there = self.0.root.join(key).exists();
        self.1.lock().unwrap().push(is_there);
        anyhow::ensure!(is_there, "the note is away");
        self.0.merge_from_disk(key, doc, changed)
    }
}

#[tokio::test]
async fn a_file_that_comes_back_as_it_was_is_merged_when_its_removal_was_not() {
    let root = support::temp_dir("back");
    let path = root.join("b.note");
    std::fs::write(&path, "one").unwrap();
    let notes = std::sync::Arc::new(NeededNotes(support::NotePersist::new(&root), vec![].into()));
    let persist: std::sync::Arc<dyn canvas_engine::Persist> = notes.clone();
    let docs =
        std::sync::Arc::new(canvas_engine::DocStore::new([("note".to_string(), persist)].into()));
    let live = docs.open("note:b.note").await.unwrap();
    let aside = root.join("aside");
    for _ in 0..2 {
        std::fs::rename(&path, &aside).unwrap();
        docs.handle_disk_changes([path.clone()].into()).await;
        assert_eq!(notes.1.lock().unwrap().last(), Some(&false));
        std::fs::rename(&aside, &path).unwrap();
        docs.handle_disk_changes([path.clone()].into()).await;
        assert_eq!(notes.1.lock().unwrap().last(), Some(&true));
        // Once it was merged it is known again.
        let merges = notes.1.lock().unwrap().len();
        docs.handle_disk_changes([path.clone()].into()).await;
        assert_eq!(notes.1.lock().unwrap().len(), merges);
    }
    assert_eq!(body(&live), "one");
}

#[tokio::test]
async fn files_in_folders_made_after_a_document_opened_merge() {
    let root = support::temp_dir("folders");
    let engine = support::engine(&root, &["note"]);
    let folder = root.join("a/b");
    let live = engine.docs.open("note:a/b/c.note").await.unwrap();
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("c.note"), "one").unwrap();
    wait_for_body(&live, "one").await;
    std::fs::write(folder.join("c.note"), "two").unwrap();
    wait_for_body(&live, "two").await;

    // Another folder in its place, as a checkout can leave.
    std::fs::remove_dir_all(root.join("a")).unwrap();
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("c.note"), "three").unwrap();
    wait_for_body(&live, "three").await;
    std::fs::write(folder.join("c.note"), "four").unwrap();
    wait_for_body(&live, "four").await;

    // The same when only the top one is reported, as when it is moved away. Windows does not move a
    // folder while one in it is watched.
    let take_away = |to: &str| match cfg!(windows) {
        true => std::fs::remove_dir_all(root.join("a")).unwrap(),
        false => std::fs::rename(root.join("a"), root.join(to)).unwrap(),
    };
    take_away("old");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("c.note"), "five").unwrap();
    wait_for_body(&live, "five").await;
    std::fs::write(folder.join("c.note"), "six").unwrap();
    wait_for_body(&live, "six").await;

    // With two documents in folders side by side, both are followed again.
    let other = engine.docs.open("note:a/d/e.note").await.unwrap();
    std::fs::create_dir_all(root.join("a/d")).unwrap();
    std::fs::write(root.join("a/d/e.note"), "one").unwrap();
    wait_for_body(&other, "one").await;
    take_away("older");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::create_dir_all(root.join("a/d")).unwrap();
    std::fs::write(folder.join("c.note"), "seven").unwrap();
    std::fs::write(root.join("a/d/e.note"), "two").unwrap();
    wait_for_body(&live, "seven").await;
    wait_for_body(&other, "two").await;
    std::fs::write(folder.join("c.note"), "eight").unwrap();
    std::fs::write(root.join("a/d/e.note"), "three").unwrap();
    wait_for_body(&live, "eight").await;
    wait_for_body(&other, "three").await;
}

#[tokio::test]
async fn a_late_event_for_a_merged_change_keeps_newer_edits() {
    let root = support::temp_dir("late");
    let path = root.join("l.note");
    std::fs::write(&path, "one").unwrap();
    let engine = support::engine(&root, &["note"]);
    let live = engine.docs.open("note:l.note").await.unwrap();
    std::fs::write(&path, "disk").unwrap();
    engine.docs.handle_disk_changes([path.clone()].into()).await;
    assert_eq!(body(&live), "disk");
    // The watcher can report one change twice; the second time there is nothing new to merge.
    append(&live, " and page");
    engine.docs.handle_disk_changes([path.clone()].into()).await;
    assert_eq!(body(&live), "disk and page");
}

/// Notes that load slowly, and count it.
struct CountedNotes(support::NotePersist, std::sync::atomic::AtomicUsize);

impl canvas_engine::Persist for CountedNotes {
    fn load(&self, key: &str, doc: &canvas_engine::yrs::Doc) -> anyhow::Result<()> {
        self.1.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(200));
        self.0.load(key, doc)
    }
    fn save(
        &self,
        key: &str,
        doc: &canvas_engine::yrs::Doc,
    ) -> anyhow::Result<Vec<std::path::PathBuf>> {
        self.0.save(key, doc)
    }
    fn watch_paths(&self, key: &str) -> Vec<std::path::PathBuf> {
        self.0.watch_paths(key)
    }
    fn merge_from_disk(
        &self,
        key: &str,
        doc: &canvas_engine::yrs::Doc,
        changed: &[std::path::PathBuf],
    ) -> anyhow::Result<()> {
        self.0.merge_from_disk(key, doc, changed)
    }
}

#[tokio::test]
async fn a_document_loads_once_when_a_call_is_cancelled_and_made_again() {
    let root = support::temp_dir("again");
    std::fs::write(root.join("a.note"), "one").unwrap();
    let notes = std::sync::Arc::new(CountedNotes(support::NotePersist::new(&root), 0.into()));
    let persist: std::sync::Arc<dyn canvas_engine::Persist> = notes.clone();
    let docs =
        std::sync::Arc::new(canvas_engine::DocStore::new([("note".to_string(), persist)].into()));
    let first = tokio::spawn({
        let docs = docs.clone();
        async move { docs.open("note:a.note").await.map(|_| ()) }
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
    first.abort();
    assert_eq!(body(&docs.open("note:a.note").await.unwrap()), "one");
    assert_eq!(notes.1.load(std::sync::atomic::Ordering::SeqCst), 1);
}

/// Notes whose files are written again, with the same content, while a merge reads them.
struct RewrittenNotes(support::NotePersist, std::sync::atomic::AtomicBool);

impl canvas_engine::Persist for RewrittenNotes {
    fn load(&self, key: &str, doc: &canvas_engine::yrs::Doc) -> anyhow::Result<()> {
        self.0.load(key, doc)
    }
    fn save(
        &self,
        key: &str,
        doc: &canvas_engine::yrs::Doc,
    ) -> anyhow::Result<Vec<std::path::PathBuf>> {
        self.0.save(key, doc)
    }
    fn watch_paths(&self, _key: &str) -> Vec<std::path::PathBuf> {
        vec![self.0.root.clone()]
    }
    fn merge_from_disk(
        &self,
        key: &str,
        doc: &canvas_engine::yrs::Doc,
        changed: &[std::path::PathBuf],
    ) -> anyhow::Result<()> {
        if self.1.swap(true, std::sync::atomic::Ordering::SeqCst) {
            return self.0.merge_from_disk(key, doc, changed);
        }
        // The first merge finds the file truncated, before its content is written again.
        let text = std::fs::read(&changed[0])?;
        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(&changed[0], "")?;
        let merged = self.0.merge_from_disk(key, doc, changed);
        std::fs::write(&changed[0], text)?;
        merged
    }
}

#[tokio::test]
async fn a_file_rewritten_during_its_merge_is_merged_again() {
    let root = support::temp_dir("rewrite");
    let path = root.join("w.note");
    std::fs::write(&path, "one").unwrap();
    let persist: std::sync::Arc<dyn canvas_engine::Persist> =
        std::sync::Arc::new(RewrittenNotes(support::NotePersist::new(&root), Default::default()));
    let docs = std::sync::Arc::new(canvas_engine::DocStore::new([("note".into(), persist)].into()));
    let live = docs.open("note:w.note").await.unwrap();
    std::fs::write(&path, "changed").unwrap();
    wait_for_body(&live, "changed").await;
}

/// Notes on a slow disk.
struct SlowNotes(support::NotePersist);

impl canvas_engine::Persist for SlowNotes {
    fn load(&self, key: &str, doc: &canvas_engine::yrs::Doc) -> anyhow::Result<()> {
        self.0.load(key, doc)
    }
    fn save(
        &self,
        key: &str,
        doc: &canvas_engine::yrs::Doc,
    ) -> anyhow::Result<Vec<std::path::PathBuf>> {
        std::thread::sleep(Duration::from_millis(600));
        self.0.save(key, doc)
    }
    fn watch_paths(&self, key: &str) -> Vec<std::path::PathBuf> {
        self.0.watch_paths(key)
    }
    fn merge_from_disk(
        &self,
        key: &str,
        doc: &canvas_engine::yrs::Doc,
        changed: &[std::path::PathBuf],
    ) -> anyhow::Result<()> {
        self.0.merge_from_disk(key, doc, changed)
    }
}

/// Notes that somebody else writes the moment they are saved.
struct OvertakenNotes(support::NotePersist, std::path::PathBuf);

impl canvas_engine::Persist for OvertakenNotes {
    fn load(&self, key: &str, doc: &canvas_engine::yrs::Doc) -> anyhow::Result<()> {
        self.0.load(key, doc)
    }
    fn save(
        &self,
        key: &str,
        doc: &canvas_engine::yrs::Doc,
    ) -> anyhow::Result<Vec<std::path::PathBuf>> {
        let files = self.0.save(key, doc);
        std::fs::write(&self.1, "changed")?;
        files
    }
    fn watch_paths(&self, key: &str) -> Vec<std::path::PathBuf> {
        self.0.watch_paths(key)
    }
    fn merge_from_disk(
        &self,
        key: &str,
        doc: &canvas_engine::yrs::Doc,
        changed: &[std::path::PathBuf],
    ) -> anyhow::Result<()> {
        self.0.merge_from_disk(key, doc, changed)
    }
}

#[tokio::test]
async fn a_change_right_after_a_save_is_not_taken_for_the_save() {
    let root = support::temp_dir("overtaken");
    let path = root.join("o.note");
    std::fs::write(&path, "one").unwrap();
    let persist: std::sync::Arc<dyn canvas_engine::Persist> =
        std::sync::Arc::new(OvertakenNotes(support::NotePersist::new(&root), path));
    let docs = std::sync::Arc::new(canvas_engine::DocStore::new([("note".into(), persist)].into()));
    let live = docs.open("note:o.note").await.unwrap();
    append(&live, " two");
    docs.flush("note:o.note").await.unwrap();
    wait_for_body(&live, "changed").await;
}

#[tokio::test]
async fn a_flush_waits_for_a_save_already_running() {
    let root = support::temp_dir("flush");
    std::fs::write(root.join("f.note"), "one").unwrap();
    let persist: std::sync::Arc<dyn canvas_engine::Persist> =
        std::sync::Arc::new(SlowNotes(support::NotePersist::new(&root)));
    let docs = std::sync::Arc::new(canvas_engine::DocStore::new([("note".into(), persist)].into()));
    let live = docs.open("note:f.note").await.unwrap();
    append(&live, " two");
    // The autosave has started and is still writing.
    while live.has_unsaved_changes() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    docs.flush_all().await;
    assert_eq!(std::fs::read_to_string(root.join("f.note")).unwrap(), "one two");
}

#[tokio::test]
async fn the_autosave_after_a_flush_leaves_a_newer_disk_change_alone() {
    let root = support::temp_dir("resave");
    let path = root.join("s.note");
    std::fs::write(&path, "one").unwrap();
    let engine = support::engine(&root, &["note"]);
    let live = engine.docs.open("note:s.note").await.unwrap();
    append(&live, " two");
    engine.docs.flush("note:s.note").await.unwrap();
    // Changed on disk just before the autosave timer of the first edit runs out.
    tokio::time::sleep(canvas_engine::docs::SAVE_DELAY - Duration::from_millis(60)).await;
    std::fs::write(&path, "changed").unwrap();
    wait_for_body(&live, "changed").await;
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "changed");
    assert_eq!(live.save_count(), 1);
}

#[tokio::test]
async fn documents_flush_side_by_side() {
    let root = support::temp_dir("flush-all");
    let persist: std::sync::Arc<dyn canvas_engine::Persist> =
        std::sync::Arc::new(SlowNotes(support::NotePersist::new(&root)));
    let docs = std::sync::Arc::new(canvas_engine::DocStore::new([("note".into(), persist)].into()));
    for name in ["a", "b", "c", "d"] {
        append(&docs.open(&format!("note:{name}.note")).await.unwrap(), name);
    }
    let start = std::time::Instant::now();
    docs.flush_all().await;
    // Each save takes 600 ms, so one after another they would take 2.4 s.
    assert!(start.elapsed() < Duration::from_millis(1800), "{:?}", start.elapsed());
    for name in ["a", "b", "c", "d"] {
        assert_eq!(std::fs::read_to_string(root.join(format!("{name}.note"))).unwrap(), name);
    }
}

#[tokio::test]
async fn a_save_merges_a_newer_file_the_watcher_has_not_reported() {
    let root = support::temp_dir("save-merge");
    let path = root.join("m.note");
    std::fs::write(&path, "one").unwrap();
    let engine = support::engine(&root, &["note"]);
    let live = engine.docs.open("note:m.note").await.unwrap();
    append(&live, " page");
    std::fs::write(&path, "one disk").unwrap();
    engine.docs.flush("note:m.note").await.unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "one disk page");
    assert_eq!(body(&live), "one disk page");
}

/// Notes that do not read while they hold an unfinished marker, and merge slowly.
struct PickyNotes(support::NotePersist);

impl canvas_engine::Persist for PickyNotes {
    fn load(&self, key: &str, doc: &canvas_engine::yrs::Doc) -> anyhow::Result<()> {
        self.0.load(key, doc)
    }
    fn save(
        &self,
        key: &str,
        doc: &canvas_engine::yrs::Doc,
    ) -> anyhow::Result<Vec<std::path::PathBuf>> {
        self.0.save(key, doc)
    }
    fn watch_paths(&self, key: &str) -> Vec<std::path::PathBuf> {
        self.0.watch_paths(key)
    }
    fn merge_from_disk(
        &self,
        key: &str,
        doc: &canvas_engine::yrs::Doc,
        changed: &[std::path::PathBuf],
    ) -> anyhow::Result<()> {
        std::thread::sleep(Duration::from_millis(300));
        anyhow::ensure!(!std::fs::read_to_string(&changed[0])?.contains("<<<"), "unfinished");
        self.0.merge_from_disk(key, doc, changed)
    }
}

fn picky(root: &std::path::Path) -> std::sync::Arc<canvas_engine::DocStore> {
    let persist: std::sync::Arc<dyn canvas_engine::Persist> =
        std::sync::Arc::new(PickyNotes(support::NotePersist::new(root)));
    std::sync::Arc::new(
        canvas_engine::DocStore::new([("note".into(), persist)].into())
            .locking_in(root.join("locks")),
    )
}

#[tokio::test]
async fn a_save_waits_for_a_file_that_cannot_be_merged_yet() {
    let root = support::temp_dir("picky");
    let path = root.join("p.note");
    std::fs::write(&path, "one").unwrap();
    let docs = picky(&root);
    let live = docs.open("note:p.note").await.unwrap();
    append(&live, " page");
    std::fs::write(&path, "one <<<").unwrap();
    assert!(docs.flush("note:p.note").await.is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "one <<<");
    assert!(live.has_unsaved_changes());
    std::fs::write(&path, "one disk").unwrap();
    docs.flush("note:p.note").await.unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "one disk page");

    // Nor is a removed file written back while its removal cannot be merged.
    append(&live, " more");
    std::fs::remove_file(&path).unwrap();
    assert!(docs.flush("note:p.note").await.is_err());
    assert!(docs.flush("note:p.note").await.is_err());
    assert!(!path.exists());
    std::fs::write(&path, "one disk page").unwrap();
    docs.flush("note:p.note").await.unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "one disk page more");

    // A stopping engine saves its edits even so.
    append(&live, " last");
    std::fs::write(&path, "one <<<").unwrap();
    docs.flush_all().await;
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "one disk page more last");
}

#[tokio::test]
async fn a_save_waits_for_a_merge_already_running() {
    let root = support::temp_dir("merging");
    let path = root.join("g.note");
    std::fs::write(&path, "one").unwrap();
    let docs = picky(&root);
    let live = docs.open("note:g.note").await.unwrap();
    std::fs::write(&path, "one disk").unwrap();
    let merge = tokio::spawn({
        let (docs, path) = (docs.clone(), path.clone());
        async move { docs.handle_disk_changes([path].into()).await }
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    append(&live, " page");
    docs.flush("note:g.note").await.unwrap();
    merge.await.unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "one disk page");
}

#[tokio::test]
async fn a_merge_goes_on_when_its_call_is_cancelled() {
    let root = support::temp_dir("cut");
    let path = root.join("c.note");
    std::fs::write(&path, "one").unwrap();
    let docs = picky(&root);
    let live = docs.open("note:c.note").await.unwrap();
    std::fs::write(&path, "one disk").unwrap();
    let merge = tokio::spawn({
        let (docs, path) = (docs.clone(), path.clone());
        async move { docs.handle_disk_changes([path].into()).await }
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    append(&live, " page");
    merge.abort();
    docs.flush("note:c.note").await.unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "one disk page");
}

#[tokio::test]
async fn a_save_waits_while_another_engine_saves_the_document() {
    let root = support::temp_dir("locked");
    std::fs::write(root.join("k.note"), "one").unwrap();
    let docs = picky(&root);
    let live = docs.open("note:k.note").await.unwrap();
    append(&live, " two");
    docs.flush("note:k.note").await.unwrap();
    let lock = std::fs::read_dir(root.join("locks"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.extension().is_some_and(|e| e == "lock"))
        .unwrap();
    let held = std::fs::File::open(lock).unwrap();
    held.lock().unwrap();
    append(&live, " three");
    assert!(docs.flush("note:k.note").await.is_err());
    assert_eq!(std::fs::read_to_string(root.join("k.note")).unwrap(), "one two");
    drop(held);
    docs.flush("note:k.note").await.unwrap();
    assert_eq!(std::fs::read_to_string(root.join("k.note")).unwrap(), "one two three");
}

/// Notes that keep a folder of their own, of which only the note itself matters.
struct FolderNotes(support::NotePersist);

impl canvas_engine::Persist for FolderNotes {
    fn load(&self, key: &str, doc: &canvas_engine::yrs::Doc) -> anyhow::Result<()> {
        self.0.load(key, doc)
    }
    fn save(
        &self,
        key: &str,
        doc: &canvas_engine::yrs::Doc,
    ) -> anyhow::Result<Vec<std::path::PathBuf>> {
        self.0.save(key, doc)
    }
    fn watch_paths(&self, _key: &str) -> Vec<std::path::PathBuf> {
        vec![self.0.root.clone()]
    }
    fn merge_from_disk(
        &self,
        key: &str,
        doc: &canvas_engine::yrs::Doc,
        changed: &[std::path::PathBuf],
    ) -> anyhow::Result<()> {
        self.0.merge_from_disk(key, doc, changed)
    }
}

#[tokio::test]
async fn a_file_that_cannot_be_read_does_not_hold_up_saves() {
    let root = support::temp_dir("unreadable");
    std::fs::write(root.join("u.note"), "one").unwrap();
    let persist: std::sync::Arc<dyn canvas_engine::Persist> =
        std::sync::Arc::new(FolderNotes(support::NotePersist::new(&root)));
    let docs = std::sync::Arc::new(canvas_engine::DocStore::new([("note".into(), persist)].into()));
    let live = docs.open("note:u.note").await.unwrap();
    // (Root reads it anyway, and then this is an ordinary new file.)
    let stray = root.join("stray");
    std::fs::write(&stray, "x").unwrap();
    #[cfg(unix)]
    std::fs::set_permissions(&stray, std::os::unix::fs::PermissionsExt::from_mode(0o000)).unwrap();
    // A program that keeps it to itself, as Excel does with an open workbook.
    #[cfg(windows)]
    let _kept = {
        let mut options = std::fs::OpenOptions::new();
        std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, 0);
        options.read(true).open(&stray).unwrap()
    };
    append(&live, " two");
    docs.flush("note:u.note").await.unwrap();
    assert_eq!(std::fs::read_to_string(root.join("u.note")).unwrap(), "one two");
}

#[tokio::test]
async fn a_deleted_document_comes_back_with_its_last_words() {
    let root = support::temp_dir("deleted");
    let path = root.join("team/d.note");
    std::fs::create_dir_all(root.join("team")).unwrap();
    std::fs::write(&path, "one").unwrap();
    let persist: std::sync::Arc<dyn canvas_engine::Persist> =
        std::sync::Arc::new(support::NotePersist::new(&root));
    let docs = std::sync::Arc::new(
        canvas_engine::DocStore::new([("note".into(), persist)].into()).in_project(root.clone()),
    );
    let deleted = root.join(".state/deleted");
    let live = docs.open("note:team/d.note").await.unwrap();
    append(&live, " two");

    // While a page shows it, it stays.
    let page = live.page();
    let why = docs.take_away("note:team/d.note", &deleted).await.unwrap_err();
    assert!(why.is::<canvas_engine::docs::StillOpen>());
    assert!(path.exists());
    drop(page);

    let name = docs.take_away("note:team/d.note", &deleted).await.unwrap();
    assert!(!path.exists());
    assert!(docs.get("note:team/d.note").is_none());
    assert!(docs.take_away("note:team/d.note", &deleted).await.is_err());

    // One who still holds the document does not write the file again.
    assert!(live.is_gone());
    append(&live, " three");
    assert!(docs.flush("note:team/d.note").await.is_err());
    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
    assert!(!path.exists());

    // What has taken its place stays.
    std::fs::write(&path, "another").unwrap();
    assert!(docs.put_back(&name, &deleted).await.is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "another");
    std::fs::remove_file(&path).unwrap();
    assert!(docs.put_back("../team", &deleted).await.is_err());
    docs.put_back(&name, &deleted).await.unwrap();
    assert_eq!(body(&docs.open("note:team/d.note").await.unwrap()), "one two");
    assert!(docs.put_back(&name, &deleted).await.is_err());
}

/// Notes that are a folder with a file in it, as a board is.
struct BoardNotes(support::NotePersist);

impl canvas_engine::Persist for BoardNotes {
    fn load(&self, key: &str, doc: &canvas_engine::yrs::Doc) -> anyhow::Result<()> {
        self.0.load(&format!("{key}/body.note"), doc)
    }
    fn save(
        &self,
        key: &str,
        doc: &canvas_engine::yrs::Doc,
    ) -> anyhow::Result<Vec<std::path::PathBuf>> {
        self.0.save(&format!("{key}/body.note"), doc)
    }
    fn watch_paths(&self, key: &str) -> Vec<std::path::PathBuf> {
        self.0.watch_paths(&format!("{key}/body.note"))
    }
    fn merge_from_disk(
        &self,
        key: &str,
        doc: &canvas_engine::yrs::Doc,
        changed: &[std::path::PathBuf],
    ) -> anyhow::Result<()> {
        self.0.merge_from_disk(&format!("{key}/body.note"), doc, changed)
    }
}

#[tokio::test]
async fn a_folder_that_comes_back_after_a_delete_is_followed_again() {
    let root = support::temp_dir("deleted-folder");
    let path = root.join("plan/body.note");
    std::fs::create_dir_all(root.join("plan")).unwrap();
    std::fs::write(&path, "one").unwrap();
    let persist: std::sync::Arc<dyn canvas_engine::Persist> =
        std::sync::Arc::new(BoardNotes(support::NotePersist::new(&root)));
    let docs = std::sync::Arc::new(
        canvas_engine::DocStore::new([("note".into(), persist)].into()).in_project(root.clone()),
    );
    let deleted = root.join(".state/deleted");
    docs.open("note:plan").await.unwrap();
    let name = docs.take_away("note:plan", &deleted).await.unwrap();
    assert!(!root.join("plan").exists());
    // Until nothing of the delete is still to be reported.
    tokio::time::sleep(Duration::from_millis(600)).await;
    docs.put_back(&name, &deleted).await.unwrap();
    let live = docs.open("note:plan").await.unwrap();
    assert_eq!(body(&live), "one");
    std::fs::write(&path, "two").unwrap();
    wait_for_body(&live, "two").await;
}
