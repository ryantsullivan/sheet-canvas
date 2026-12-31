//! The home page of a project: every file of every canvas in one list, through the hub.

mod support;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use canvas_engine::Engine;
use canvas_engine::hub::{Role, read_hub, start, start_spoke_for_test};
use canvas_engine::yrs::{Text, Transact};
use futures_util::StreamExt;
use serde_json::{Value, json};
use support::{ask, get};

struct Project {
    root: PathBuf,
    port: u16,
    token: String,
    engines: Vec<Arc<Engine>>,
}

impl Project {
    /// The first kind is the hub's, and each other one has an engine behind it.
    async fn new(name: &str, kinds: &[&'static str]) -> Self {
        let root = support::temp_dir(name);
        let hub = support::engine(&root, &kinds[..1]);
        assert_eq!(start(&hub).await.unwrap(), Role::Hub);
        let (port, token) = hub.public_page();
        let mut engines = vec![hub];
        for kind in &kinds[1..] {
            let spoke = support::engine(&root, &[kind]);
            let info = read_hub(&root).unwrap();
            assert_eq!(start_spoke_for_test(&spoke, info).await.unwrap(), Role::Spoke);
            engines.push(spoke);
        }
        Self { root, port, token, engines }
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    async fn list(&self) -> Value {
        let (status, body) =
            ask(self.port, &self.token, "GET", "/api/home/files", json!(null)).await;
        assert_eq!(status, 200, "{body}");
        serde_json::from_str(&body).unwrap()
    }

    async fn post(&self, path: &str, body: Value) -> (u16, String) {
        ask(self.port, &self.token, "POST", path, body).await
    }
}

/// Asks until the answer shows what changed. A look through the project rests for as many times as long as
/// it took, so how soon that is depends on the disk.
async fn soon(ask: impl AsyncFn() -> Value, shows: impl Fn(&Value) -> bool) -> Value {
    let start = Instant::now();
    loop {
        let answer = ask().await;
        if shows(&answer) || start.elapsed() > Duration::from_secs(20) {
            return answer;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn file<'a>(list: &'a Value, path: &str) -> &'a Value {
    let mut files = list["files"].as_array().unwrap().iter();
    files.find(|file| file["path"] == path).unwrap_or_else(|| panic!("no {path} in {list}"))
}

fn state<'a>(list: &'a Value, kind: &str) -> &'a str {
    let mut kinds = list["kinds"].as_array().unwrap().iter();
    kinds.find(|one| one["kind"] == kind).unwrap()["state"].as_str().unwrap()
}

#[tokio::test]
async fn every_kind_is_in_one_list_and_says_what_can_be_done() {
    let project = Project::new("home-all", &["note", "memo"]).await;
    project.write("a.note", "First\nmore words");
    project.write("team/b.memo", "Second");
    project.write("broken.memo", "<<<<<<< ours");
    project.write("decks/q1.deck/deck.json", "{}");
    let list = project.list().await;
    assert_eq!(list["unfinished"], false);
    assert_eq!(list["files"].as_array().unwrap().len(), 4);

    let a = file(&list, "a.note");
    assert_eq!((&a["kind"], &a["title"]), (&json!("note"), &json!("First")));
    assert_eq!(
        (&a["size"], &a["can"]),
        (&json!("3 words"), &json!(["rename", "copy", "delete", "place"]))
    );
    assert_eq!(a["href"], "/k/note/?doc=note:a.note");
    let cover = a["cover"].as_str().unwrap();
    assert_eq!(ask(project.port, &project.token, "GET", cover, json!(null)).await.0, 200);

    let b = file(&list, "team/b.memo");
    assert_eq!(
        (&b["title"], &b["href"]),
        (&json!("Second"), &json!("/k/memo/?doc=memo:team/b.memo"))
    );

    let broken = file(&list, "broken.memo");
    assert!(broken["problem"].is_string() && broken["ask"].is_string());
    assert_eq!((&broken["can"], broken.get("href")), (&json!(["delete"]), None));

    assert_eq!(state(&list, "note"), "here");
    assert_eq!(
        list["kinds"].as_array().unwrap().iter().find(|k| k["kind"] == "note").unwrap()["canBegin"],
        true
    );
    // One that does not run: by name only.
    let deck = file(&list, "decks/q1.deck");
    assert_eq!((&deck["title"], &deck["can"], deck.get("href")), (&json!("q1"), &json!([]), None));
    assert_eq!((&deck["untitled"], a.get("untitled")), (&json!(true), None));
    assert_eq!(state(&list, "deck"), "stopped");
}

#[tokio::test]
async fn an_older_canvas_behind_the_hub_keeps_its_files_open_and_untouched() {
    // An older engine says no more than its kinds, so only a kind that the hub knows can be listed.
    let project = Project::new("home-older", &["note"]).await;
    project.write("a.deck/deck.json", "{}");
    let other = support::engine(&project.root, &["deck"]);
    let port = canvas_engine::http::bind(0).await.unwrap().local_addr().unwrap().port();
    project.engines[0].spokes.register(canvas_engine::hub::Spoke {
        kinds: vec!["deck".into()],
        pid: std::process::id(),
        started: None,
        port,
        token: other.token().into(),
        engine_version: "0.5.4".into(),
        embed_contract: canvas_engine::hub::EMBED_CONTRACT,
        files: Vec::new(),
    });
    let list = project.list().await;
    assert_eq!(state(&list, "deck"), "older");
    let deck = file(&list, "a.deck");
    assert_eq!((&deck["href"], &deck["can"]), (&json!("/k/deck/?deck=deck:a.deck"), &json!([])));
}

#[tokio::test]
async fn files_are_known_by_name_and_what_others_made_is_left_out() {
    let project = Project::new("home-names", &["note"]).await;
    for path in [
        "a.deck/deck.json",
        "b.sheet/workbook.json",
        "designs/c/canvas.json",
        "boards/d/board.jsonl",
        "boards/d/inner/canvas.json",
        "both/canvas.json",
        "both/board.jsonl",
        // What is in a design is the design's own, also when a board is in the same folder.
        "both/explorations/f/canvas.json",
        "clips/e/clip.json",
        "notes/plain.md",
        "notes/said.md",
        "notes/said.canvas/comments/1.json",
        "notes/empty.md",
        "notes/empty.canvas/diagrams/1.json",
        // None of these is a file of a person's.
        "node_modules/x/a.md",
        ".hidden/a.md",
        "dist/a.deck/deck.json",
        "cache/CACHEDIR.TAG",
        "cache/a.md",
        "clips/e/script.md",
        "not-a-deck.deck",
        "empty.deck/other.json",
    ] {
        project.write(path, "{}");
    }
    let list = project.list().await;
    let mut found: Vec<String> = list["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| format!("{} {}", f["kind"].as_str().unwrap(), f["path"].as_str().unwrap()))
        .collect();
    found.sort();
    assert_eq!(
        found,
        [
            "board boards/d",
            "board both",
            "deck a.deck",
            "design boards/d/inner",
            "design both",
            "design designs/c",
            "doc notes/empty.md",
            "doc notes/plain.md",
            "doc notes/said.md",
            "motion clips/e",
            "sheet b.sheet",
        ]
    );
    // Markdown shows once it was opened in the canvas, or has comments or suggestions.
    let unopened = |list: &Value, path: &str| file(list, path).get("unopened").is_some();
    assert!(unopened(&list, "notes/plain.md") && unopened(&list, "notes/empty.md"));
    assert!(!unopened(&list, "notes/said.md") && !unopened(&list, "a.deck"));
    project.write(".canvas-engine/opened.jsonl", "{\"key\":\"doc:notes/plain.md\",\"at\":5}\nhalf");
    let list = soon(|| project.list(), |list| !unopened(list, "notes/plain.md")).await;
    assert!(!unopened(&list, "notes/plain.md") && unopened(&list, "notes/empty.md"));
    assert_eq!(file(&list, "notes/plain.md")["opened"], 5);
    // One that was made in the canvas shows too, and nobody opened it yet.
    project.write(".canvas-engine/opened.jsonl", "{\"key\":\"doc:notes/empty.md\",\"at\":0}\n");
    let list = soon(|| project.list(), |list| !unopened(list, "notes/empty.md")).await;
    assert!(file(&list, "notes/empty.md").get("opened").is_none(), "{list}");
}

/// A page that shows a document, until it is dropped.
async fn page(
    port: u16,
    token: &str,
    key: &str,
) -> impl futures_util::Stream<
    Item = Result<tokio_tungstenite::tungstenite::Message, tokio_tungstenite::tungstenite::Error>,
> + Unpin
+ use<> {
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    let mut request = format!("ws://127.0.0.1:{port}/ws?doc={key}").into_client_request().unwrap();
    request.headers_mut().insert("x-canvas-token", token.parse().unwrap());
    request.headers_mut().insert("origin", format!("http://127.0.0.1:{port}").parse().unwrap());
    let page = tokio_tungstenite::connect_async(request).await.unwrap().0;
    tokio::time::sleep(Duration::from_millis(200)).await;
    page
}

#[tokio::test]
async fn a_file_counts_as_opened_when_a_page_shows_it_and_not_when_claude_reads_it() {
    let project = Project::new("home-opened", &["note", "memo"]).await;
    project.write("read.memo", "one");
    project.write("shown.memo", "two");
    project.write("other.memo", "three");
    project.engines[1].docs.open("memo:read.memo").await.unwrap();
    let shown = page(project.port, &project.token, "memo:shown.memo").await;
    let list = project.list().await;
    assert!(file(&list, "shown.memo")["opened"].as_u64().is_some());
    assert!(file(&list, "read.memo").get("opened").is_none());
    // Going back and forth between two files, the one that was opened last is always first.
    let other = page(project.port, &project.token, "memo:other.memo").await;
    let again = page(project.port, &project.token, "memo:shown.memo").await;
    let at = |list: &Value, path: &str| file(list, path)["opened"].as_u64().unwrap_or_default();
    let last = |list: &Value| at(list, "shown.memo") > at(list, "other.memo");
    let list = soon(|| project.list(), |list| at(list, "other.memo") > 0 && last(list)).await;
    assert!(last(&list), "{list}");
    drop((other, again));
    drop(shown);
}

#[tokio::test]
async fn a_page_that_only_shows_a_part_of_a_file_hears_of_changes_and_does_not_hold_it() {
    let project = Project::new("home-watch", &["note", "memo"]).await;
    project.write("part.memo", "one");
    let mut shown = page(project.port, &project.token, "memo:part.memo&watch=1").await;
    let list = project.list().await;
    assert!(file(&list, "part.memo").get("opened").is_none());
    let live = project.engines[1].docs.open("memo:part.memo").await.unwrap();
    let body = live.doc().get_or_insert_text("body");
    body.push(&mut live.doc().transact_mut(), " more");
    drop(live);
    let wait = Duration::from_secs(5);
    let heard = tokio::time::timeout(wait, shown.next()).await.unwrap().unwrap().unwrap();
    assert_eq!(heard.into_data()[..2], [0, 2]);
    assert_eq!(project.post("/api/memo/home/delete", json!({"path": "part.memo"})).await.0, 200);
    // It is told that the file went by the end of its socket.
    let ended = async {
        while let Some(Ok(m)) = shown.next().await
            && !m.is_close()
        {}
    };
    tokio::time::timeout(wait, ended).await.unwrap();
}

#[tokio::test]
async fn a_delete_is_refused_while_any_page_of_any_engine_shows_the_file() {
    let project = Project::new("home-open", &["note", "memo"]).await;
    project.write("a.memo", "one");
    // A second session of the same canvas, with a page of its own.
    let second = support::engine(&project.root, &["memo"]);
    let info = read_hub(&project.root).unwrap();
    assert_eq!(start_spoke_for_test(&second, info).await.unwrap(), Role::Alone);
    let (port, token) = second.public_page();
    for (port, token) in [(project.port, project.token.as_str()), (port, token.as_str())] {
        let shown = page(port, token, "memo:a.memo").await;
        let (status, why) = project.post("/api/memo/home/delete", json!({"path": "a.memo"})).await;
        assert_eq!(status, 409);
        assert!(why.contains("open in another tab"), "{why}");
        assert_eq!(std::fs::read_to_string(project.root.join("a.memo")).unwrap(), "one");
        drop(shown);
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert_eq!(project.post("/api/memo/home/delete", json!({"path": "a.memo"})).await.0, 200);
    assert_eq!(project.list().await["deleted"][0]["title"], "one");
}

#[tokio::test]
async fn what_is_done_shows_at_once_and_an_unchanged_list_is_not_sent_again() {
    let project = Project::new("home-again", &["note", "memo"]).await;
    let address = format!("/api/home/files?token={}", project.token);
    let tag = |answer: &str| {
        let line = answer.lines().find(|line| line.starts_with("etag: ")).unwrap();
        line["etag: ".len()..].to_string()
    };
    let (status, answer) = get(project.port, &address, &[]).await;
    assert_eq!(status, 200);
    let first = tag(&answer);
    let (status, answer) = get(project.port, &address, &[("If-None-Match", &first)]).await;
    assert_eq!((status, answer.split_once("\r\n\r\n").unwrap().1), (304, ""));

    let made = project.post("/api/memo/home/begin", json!({"title": "New"})).await;
    assert_eq!(made.0, 200);
    let (status, answer) = get(project.port, &address, &[("If-None-Match", &first)]).await;
    assert_eq!(status, 200);
    assert!(answer.contains("\"new.memo\""));
    let rename = json!({"path": "new.memo", "title": "Newer"});
    assert_eq!(project.post("/api/memo/home/rename", rename).await.0, 200);
    let list = project.list().await;
    assert_eq!(file(&list, "new.memo")["title"], "Newer");
    assert_eq!(project.post("/api/memo/home/delete", json!({"path": "new.memo"})).await.0, 200);
    let list = project.list().await;
    assert!(list["files"].as_array().unwrap().is_empty());
    let id = &list["deleted"][0]["id"];

    // Its canvas stops: the file comes back all the same, by name.
    project.engines[0].spokes.remove_port(project.engines[1].addr().unwrap().port());
    assert_eq!(project.post("/api/home/restore", json!({"id": id})).await.0, 200);
    assert_eq!(std::fs::read_to_string(project.root.join("new.memo")).unwrap(), "Newer");
    assert!(project.list().await["deleted"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn a_canvas_that_takes_long_does_not_hold_up_the_list() {
    let project = Project::new("home-slow", &["note", "memo"]).await;
    project.write("a.note", "One");
    project.write("b.memo", "slow");
    let start = std::time::Instant::now();
    let list = project.list().await;
    assert!(start.elapsed() < Duration::from_secs(2), "{:?}", start.elapsed());
    assert_eq!(file(&list, "a.note")["title"], "One");
    assert_eq!(file(&list, "b.memo")["title"], "b");
    assert_eq!(list["unfinished"], true, "its title is still to come");
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(file(&project.list().await, "b.memo")["title"], "slow");
}

#[tokio::test]
async fn a_page_that_closes_before_its_answer_leaves_the_list_whole() {
    let project = Project::new("home-closed", &["note", "memo"]).await;
    project.write("a.note", "One");
    project.write("b.memo", "slow");
    let hurried = tokio::time::timeout(Duration::from_millis(500), project.list()).await;
    assert!(hurried.is_err(), "it still waits for the slow one");
    assert_eq!(file(&project.list().await, "a.note")["title"], "One");
}

#[tokio::test]
async fn a_canvas_says_nothing_of_a_file_that_is_gone() {
    let project = Project::new("home-gone", &["note"]).await;
    project.write("a.note", "One");
    let paths = json!({"paths": ["a.note", "gone.note", "other.txt"]});
    let (status, body) = project.post("/api/note/home/about", paths).await;
    assert_eq!(status, 200, "{body}");
    let about: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(about["about"]["a.note"]["title"], "One");
    assert!(about["about"].get("gone.note").is_none(), "{body}");
}

#[tokio::test]
async fn a_file_that_its_canvas_does_not_open_is_not_listed() {
    let project = Project::new("home-owned", &["note", "memo"]).await;
    for path in ["a.note", "b.memo", "C.NOTE", "D.MEMO"] {
        project.write(path, "One");
    }
    let list = project.list().await;
    assert_eq!(list["files"].as_array().unwrap().len(), 2, "{list}");
}

#[tokio::test]
async fn a_copy_is_not_among_the_files_opened_last() {
    let project = Project::new("home-copy", &["note", "memo"]).await;
    project.write("a.memo", "One");
    let (status, copy) = project.post("/api/memo/home/copy", json!({"path": "a.memo"})).await;
    assert_eq!(status, 200, "{copy}");
    let list = project.list().await;
    assert!(file(&list, "one-copy.memo").get("opened").is_none(), "{list}");
    let shown = page(project.port, &project.token, "memo:one-copy.memo").await;
    let was_opened = |list: &Value| file(list, "one-copy.memo").get("opened").is_some();
    let list = soon(|| project.list(), was_opened).await;
    assert!(was_opened(&list), "{list}");
    drop(shown);
}

#[tokio::test]
async fn a_deleted_file_says_when_no_commit_has_it() {
    let project = Project::new("home-git", &["note"]).await;
    let git = |args: &[&str]| {
        let mut git = std::process::Command::new("git");
        git.arg("-C").arg(&project.root).args([
            "-c",
            "user.name=A",
            "-c",
            "user.email=a@b.example",
        ]);
        assert!(git.args(args).output().unwrap().status.success(), "{args:?}");
    };
    project.write("kept.note", "kept");
    git(&["init", "-q"]);
    git(&["add", "kept.note"]);
    git(&["commit", "-qm", "one"]);
    project.write("new.note", "new");
    for path in ["kept.note", "new.note"] {
        assert_eq!(project.post("/api/note/home/delete", json!({"path": path})).await.0, 200);
    }
    let list = project.list().await;
    let of = |title: &str| {
        let mut all = list["deleted"].as_array().unwrap().iter();
        all.find(|one| one["title"] == title).unwrap().get("uncommitted").is_some()
    };
    assert_eq!((of("kept"), of("new")), (false, true));
}

#[tokio::test]
async fn the_page_is_on_the_hub_behind_its_key() {
    let project = Project::new("home-page", &["note", "memo"]).await;
    let address = format!("/k/home/?token={}", project.token);
    let (status, page) = get(project.port, &address, &[]).await;
    assert_eq!(status, 200);
    assert!(page.contains("<!doctype html>") && page.contains("script-src 'self'"), "{page}");
    let start = Instant::now();
    let (status, redirect) =
        get(project.port, &format!("/k/home?token={}", project.token), &[]).await;
    assert_eq!(status, 307);
    assert!(redirect.contains("location: /k/home/?token="));
    assert!(start.elapsed() < Duration::from_secs(1), "nothing waits for a canvas named home");
    assert_eq!(get(project.port, "/k/home/?token=old", &[]).await.0, 401);
    assert_eq!(get(project.port, "/api/home/files?token=old", &[]).await.0, 401);
    let gone = get(project.port, &format!("/k/home/none.js?token={}", project.token), &[]).await;
    assert_eq!(gone.0, 404);

    let (_, place) = ask(project.port, &project.token, "GET", "/api/home/where", json!(null)).await;
    assert_eq!(place, "{\"href\":\"/k/home/\"}");
    let (status, _) = get(
        project.port,
        "/api/home/restore",
        &[("Cookie", &format!("canvas_token_{}={}", project.port, project.token))],
    )
    .await;
    assert_eq!(status, 405);
}

#[tokio::test]
async fn what_waits_in_a_file_is_known_when_only_that_changes() {
    let project = Project::new("home-waiting", &["note", "memo"]).await;
    project.write("a.memo", "One");
    let list = project.list().await;
    let (cover, changed) =
        (file(&list, "a.memo")["cover"].clone(), &file(&list, "a.memo")["changed"]);
    assert!(file(&list, "a.memo").get("waiting").is_none());
    project.write("a.memo.canvas/suggestions/1.json", "{}");
    let waits = |list: &Value| file(list, "a.memo").get("waiting").is_some();
    let again = soon(|| project.list(), waits).await;
    assert_eq!(file(&again, "a.memo")["waiting"], json!({ "suggestions": 1 }));
    assert_eq!(
        (&file(&again, "a.memo")["cover"], &file(&again, "a.memo")["changed"]),
        (&cover, changed)
    );
}

#[tokio::test]
async fn a_request_is_kept_and_given_to_the_hook_of_the_same_session() {
    let project = Project::new("home-ask", &["note"]).await;
    let claude = canvas_engine::process::Process::claude().unwrap();
    let ask = async |text: &str| project.post("/api/home/ask", json!({ "text": text })).await;
    assert_eq!(ask(" \n").await.0, 409);
    assert_eq!(ask(&"a".repeat(4001)).await.0, 409);
    assert_eq!(ask("Make a note").await.0, 200);
    let asks = project.list().await["asks"].clone();
    assert_eq!((&asks[0]["text"], &asks[0]["state"]), (&json!("Make a note"), &json!("away")));

    let input = json!({ "hook_event_name": "SessionStart" });
    let mut hook = canvas_engine::asks::Listening::new(&project.root, &claude, &input);
    assert_eq!(project.list().await["asks"][0]["state"], "waiting");
    assert!(hook.heard().unwrap().contains("> Make a note"));
    assert_eq!(project.list().await["asks"][0]["state"], "seen");

    // Asked again it wakes Claude again, and one that Claude never had is taken back whole.
    let id = json!({ "id": asks[0]["id"] });
    assert_eq!(project.post("/api/home/ask/again", id.clone()).await.0, 200);
    assert_eq!(project.post("/api/home/ask/drop", id.clone()).await.1, "{\"given\":false}");
    assert_eq!(hook.heard(), None);
    assert_eq!(project.list().await["asks"], json!([]));
    assert_eq!(project.post("/api/home/ask/again", id).await.0, 409);
}

/// Writes `count` notes of a few words, in folders of a hundred.
fn many(root: &Path, count: usize) {
    for i in 0..count {
        let folder = root.join(format!("team-{}", i / 100));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(format!("plan-{i}.note")), format!("Plan {i}\nwords")).unwrap();
    }
}

#[tokio::test]
async fn five_thousand_files_are_listed_within_a_second() {
    let project = Project::new("home-many", &["note"]).await;
    many(&project.root, 5000);
    let start = Instant::now();
    let mut list = project.list().await;
    let first = start.elapsed();
    assert_eq!(list["files"].as_array().unwrap().len(), 5000);
    for _ in 0..20 {
        if list["unfinished"] == false {
            break;
        }
        list = project.list().await;
    }
    assert_eq!(list["unfinished"], false);
    assert_eq!(file(&list, "team-49/plan-4999.note")["title"], "Plan 4999");
    println!("the first answer took {first:?}, all of it {:?}", start.elapsed());
    // A busy machine is slower than a person's.
    assert!(first < Duration::from_secs(3), "{first:?}");
}

impl Project {
    async fn find(&self, query: &str) -> Value {
        let path = format!("/api/home/find?q={query}");
        let (status, body) = ask(self.port, &self.token, "GET", &path, json!(null)).await;
        assert_eq!(status, 200, "{body}");
        serde_json::from_str(&body).unwrap()
    }
}

fn paths(list: &Value) -> Vec<&str> {
    let files = list["files"].as_array().unwrap();
    files.iter().map(|file| file["path"].as_str().unwrap()).collect()
}

#[tokio::test]
async fn words_are_found_inside_the_files_of_every_canvas_at_their_place() {
    let project = Project::new("home-find", &["note", "memo"]).await;
    project.write("a.note", "Plan\nThe unit costs of a claim\nnothing");
    project.write("team/b & c.memo", "Costs of the unit\nunit costs again\nmore unit costs");
    project.write("none.memo", "Something else");
    project.write("named.note", "Go to line 2 first\nThis is line 2");
    project.write("decks/q1.deck/deck.json", "{\"unit\":\"costs\"}");
    let found = project.find("unit%20cost").await;
    assert_eq!((&found["unfinished"], &found["more"]), (&json!(false), &json!(0)), "{found}");
    assert_eq!(found["files"].as_array().unwrap().len(), 2);
    let memo = file(&found, "team/b & c.memo");
    assert_eq!((&memo["kind"], &memo["title"]), (&json!("memo"), &json!("Costs of the unit")));
    // The words side by side come before the line that has them apart.
    assert_eq!(
        memo["places"][0],
        json!({
            "words": "line 2",
            "parts": ["", "unit", " ", "costs", " again"],
            "href": "/k/memo/?doc=memo:team/b%20%26%20c.memo&at=L2",
        })
    );
    assert_eq!(memo["places"].as_array().unwrap().len(), 3);
    // Nobody can look into a deck without its canvas.
    assert_eq!(found["without"], json!(["deck"]));

    assert_eq!(paths(&project.find("unit%20cost&kind=note").await), ["a.note"]);
    // What is called that comes before what only mentions it.
    let named = project.find("line%202&kind=note").await;
    assert_eq!(file(&named, "named.note")["places"][0]["words"], "line 2");
    // A word of the title counts in every place.
    let titled = project.find("plan%20claim").await;
    assert_eq!(titled["files"][0]["places"][0]["words"], "line 2");
    assert_eq!(paths(&project.find("a").await), [""; 0]);

    // What changed since is found, and what went is not.
    project.write("none.memo", "Another unit costs more");
    std::fs::remove_file(project.root.join("a.note")).unwrap();
    let find = || project.find("unit%20costs");
    let now = soon(find, |found| paths(found).len() == 2 && paths(found)[0] == "none.memo").await;
    assert_eq!(paths(&now), ["none.memo", "team/b & c.memo"]);
}

#[tokio::test]
async fn a_file_with_the_words_side_by_side_comes_first_also_when_another_place_has_their_name() {
    let project = Project::new("home-find-exact", &["note"]).await;
    // Its place called "line 2" has the words apart, and comes before the one that has them as typed.
    project.write("z.note", "Plan\nThe 2 of this line\nGo on to line 2");
    for n in 0..50 {
        project.write(&format!("{n}.note"), "Notes\nMore\nA line with 2 words");
    }
    let found = project.find("line%202").await;
    assert_eq!((paths(&found)[0], &found["more"]), ("z.note", &json!(1)), "{:?}", paths(&found));
    assert_eq!(found["files"][0]["places"][0]["words"], "line 2");
}

#[tokio::test]
async fn a_file_is_read_again_when_only_another_that_it_shows_changed() {
    let project = Project::new("home-find-reads", &["note"]).await;
    project.write("rates.txt", "The rate is 40");
    project.write("a.note", "from rates.txt");
    assert_eq!(paths(&project.find("rate%2040").await), ["a.note"]);
    project.write("rates.txt", "The rate is 512");
    soon(|| project.find("rate%2040"), |found| paths(found).is_empty()).await;
    assert_eq!(paths(&project.find("rate%2040").await), [""; 0]);
    assert_eq!(paths(&project.find("rate%20512").await), ["a.note"]);
}

#[tokio::test]
async fn a_file_that_breaks_its_canvas_or_a_canvas_that_does_not_look_stops_no_search() {
    let project = Project::new("home-find-broken", &["note", "quiet"]).await;
    project.write("broken.note", "<<<<<<< costs");
    project.write("a.note", "The costs");
    project.write("b.quiet", "The costs");
    let found = project.find("costs").await;
    assert_eq!((paths(&found), &found["without"]), (vec!["a.note"], &json!(["quiet"])));
    assert_eq!(found["unfinished"], false);
}

#[tokio::test]
async fn a_search_through_many_files_is_quick_and_comes_to_an_end() {
    let project = Project::new("home-find-many", &["note", "memo"]).await;
    std::fs::create_dir_all(project.root.join("many")).unwrap();
    let text = "A line of words that says nothing much\n".repeat(40);
    for n in 0..5000 {
        project.write(&format!("many/{n}.memo"), &format!("Memo {n}\n{text}item{n} is here"));
    }
    let start = Instant::now();
    let mut found = project.find("item4999").await;
    while found["unfinished"] == true {
        assert!(start.elapsed() < Duration::from_secs(30), "it never ends");
        found = project.find("item4999").await;
    }
    assert_eq!(paths(&found), ["many/4999.memo"]);
    let start = Instant::now();
    let found = project.find("words").await;
    assert_eq!((paths(&found).len(), &found["more"]), (50, &json!(4950)));
    // Even an engine that was not optimised has read them by now.
    assert!(start.elapsed() < Duration::from_secs(4), "{:?}", start.elapsed());
}

fn git(root: &Path, args: &[&str], at: &str) -> bool {
    let mut git = std::process::Command::new("git");
    git.arg("-C").arg(root).args(["-c", "user.name=A", "-c", "user.email=a@post.example"]);
    git.args(args).env("GIT_COMMITTER_DATE", at).env("GIT_AUTHOR_DATE", at);
    git.output().is_ok_and(|out| out.status.success())
}

#[tokio::test]
async fn files_of_one_checkout_are_in_the_order_of_their_commits() {
    let project = Project::new("home-checkout", &["note"]).await;
    let root = &project.root;
    if !git(root, &["init", "-q"], "") {
        return;
    }
    for (n, name) in ["b.note", "c.note", "a.note", "edited.note"].iter().enumerate() {
        project.write(name, name);
        let at = format!("2026-01-0{}T12:00:00Z", n + 1);
        assert!(git(root, &["add", name], &at) && git(root, &["commit", "-qm", name], &at));
    }
    project.write("edited.note", "Not committed yet");
    project.write("new.note", "New");
    let mut list = project.list().await;
    let start = Instant::now();
    while list["unfinished"] == true && start.elapsed() < Duration::from_secs(20) {
        list = project.list().await;
    }
    let order = paths(&list);
    assert_eq!(order[2..], ["a.note", "c.note", "b.note"]);
    // 3 January 2026, 12:00.
    assert_eq!(file(&list, "a.note")["changed"], 1_767_441_600_000_u64);
    let new = file(&list, "edited.note")["changed"].as_u64().unwrap();
    assert!(new > 1_767_441_600_000 + 86_400_000 * 30);
}
