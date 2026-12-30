//! What a canvas answers about its files, at the addresses that every kind has, through the hub.

mod support;

use std::path::Path;

use canvas_engine::hub::{Role, read_hub, start, start_spoke_for_test};
use serde_json::{Value, json};
use support::{ask, get};

/// A project with a hub for `note` and a spoke for `memo`, and the port and key of its pages.
async fn project(name: &str) -> (std::path::PathBuf, u16, String) {
    let root = support::temp_dir(name);
    let hub = support::engine(&root, &["note"]);
    assert_eq!(start(&hub).await.unwrap(), Role::Hub);
    let spoke = support::engine(&root, &["memo"]);
    let info = read_hub(&root).unwrap();
    assert_eq!(start_spoke_for_test(&spoke, info).await.unwrap(), Role::Spoke);
    let (port, token) = hub.public_page();
    (root, port, token)
}

fn read(root: &Path, path: &str) -> String {
    std::fs::read_to_string(root.join(path)).unwrap()
}

async fn done(port: u16, token: &str, path: &str, body: Value) -> Value {
    let (status, answer) = ask(port, token, "POST", path, body).await;
    assert_eq!(status, 200, "{path}: {answer}");
    serde_json::from_str(&answer).unwrap()
}

#[tokio::test]
async fn every_kind_begins_renames_copies_deletes_and_restores_through_the_hub() {
    let (root, port, token) = project("files").await;
    for kind in ["note", "memo"] {
        let post = async |what: &str, body| {
            done(port, &token, &format!("/api/{kind}/home/{what}"), body).await
        };
        let made = post("begin", json!({"title": " Q3 \n plan "})).await;
        let path = format!("q3-plan.{kind}");
        assert_eq!(
            made,
            json!({"path": path, "href": format!("/k/{kind}/?doc={kind}:q3-plan.{kind}")})
        );
        post("rename", json!({"path": path, "title": "Q4 plan"})).await;
        assert_eq!(read(&root, &path), "Q4 plan");
        let copy = post("copy", json!({"path": path})).await;
        assert_eq!(copy["path"], format!("q4-plan-copy.{kind}"));

        let id = post("delete", json!({"path": path})).await["id"].clone();
        assert!(!root.join(&path).exists());
        assert_eq!(read(&root, ".moved"), format!("{path} false"));
        let gone = canvas_engine::files::deleted(&root);
        assert_eq!((gone.len(), gone[0].title.as_str()), (1, "Q4 plan"));
        assert_eq!((gone[0].kind.as_str(), &gone[0].path), (kind, &path));
        assert!(root.join(".canvas-engine/.gitignore").exists());

        let back = done(port, &token, "/api/home/restore", json!({"id": id})).await;
        assert_eq!(back, json!({"kind": kind, "path": path}));
        assert_eq!(read(&root, &path), "Q4 plan");
        assert_eq!(read(&root, ".moved"), format!("{path} true"));
        assert!(canvas_engine::files::deleted(&root).is_empty());
        let (status, why) = ask(port, &token, "POST", "/api/home/restore", json!({"id": id})).await;
        assert_eq!(status, 409);
        assert!(why.starts_with("It did not come back: "), "{why}");
    }
}

#[tokio::test]
async fn a_deleted_file_comes_back_beside_what_took_its_place() {
    let (root, port, token) = project("beside").await;
    std::fs::create_dir(root.join("team")).unwrap();
    std::fs::write(root.join("team/a.md.note"), "one").unwrap();
    let delete = json!({"path": "team/a.md.note"});
    let id = done(port, &token, "/api/note/home/delete", delete).await["id"].clone();
    std::fs::write(root.join("team/a.md.note"), "two").unwrap();
    let back = done(port, &token, "/api/home/restore", json!({"id": id})).await;
    assert_eq!(back["path"], "team/a.md-2.note");
    assert_eq!(read(&root, "team/a.md-2.note"), "one");
    assert_eq!(read(&root, "team/a.md.note"), "two");
}

#[tokio::test]
async fn what_cannot_be_done_is_refused_in_plain_words() {
    let (root, port, token) = project("refused").await;
    std::fs::write(root.join("a.note"), "one").unwrap();
    let refused = async |path: &str, body: Value| {
        let (status, why) = ask(port, &token, "POST", path, body).await;
        assert!((400..500).contains(&status), "{path}: {status} {why}");
        assert!(why.ends_with('.') && !why.contains('{'), "{path}: {why}");
        why
    };
    refused("/api/note/home/begin", json!({"title": " "})).await;
    refused("/api/note/home/rename", json!({"path": "a.note", "title": ""})).await;
    refused("/api/note/home/delete", json!({"path": "b.note"})).await;
    refused("/api/note/home/delete", json!({"path": "a.memo"})).await;
    for path in ["../a.note", "/etc/a.note", "x/../a.note", ""] {
        refused("/api/note/home/delete", json!({"path": path})).await;
    }
    let why = refused("/api/song/home/begin", json!({"title": "One"})).await;
    assert!(why.contains("not running"), "{why}");
    refused("/api/home/restore", json!({"id": "../../a"})).await;

    std::fs::write(root.join("b.note"), "<<<<<<< ours").unwrap();
    let why = refused("/api/note/home/copy", json!({"path": "b.note"})).await;
    assert_eq!(why, "It was not copied. It has both sides of a merge in it.");

    #[cfg(unix)]
    {
        let outside = support::temp_dir("outside");
        std::fs::write(outside.join("c.note"), "theirs").unwrap();
        std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();
        refused("/api/note/home/delete", json!({"path": "link/c.note"})).await;
        assert!(outside.join("c.note").exists());
    }
    // Without the key, or from another page, nothing is done.
    let delete = json!({"path": "a.note"});
    let (status, _) = ask(port, "old", "POST", "/api/note/home/delete", delete).await;
    assert_eq!(status, 401);
    assert!(root.join("a.note").exists());
}

#[tokio::test]
async fn a_file_has_a_picture_or_says_whether_to_ask_again() {
    let (root, port, token) = project("cover").await;
    let words = [("a.memo", "one"), ("empty.memo", ""), ("later.memo", "later")];
    words.iter().for_each(|(name, text)| std::fs::write(root.join(name), text).unwrap());
    let cover = async |path: &str| {
        let path = format!("/api/memo/home/cover?path={path}");
        ask(port, &token, "GET", &path, json!(null)).await
    };
    let (status, light) = cover("a.memo").await;
    assert_eq!(status, 200);
    assert!(light.contains("PNG"));
    assert_ne!(light, cover("a.memo&dark=1").await.1);
    assert_eq!(cover("empty.memo").await.0, 204);
    assert_eq!(cover("later.memo").await.0, 503);
    assert_eq!(cover("none.memo").await.0, 404);
    assert_eq!(get(port, "/api/memo/home/cover?path=a.memo", &[]).await.0, 401);
}

#[tokio::test]
async fn a_canvas_from_before_the_home_page_says_so() {
    let root = support::temp_dir("older");
    let hub = support::engine(&root, &["oldnote"]);
    start(&hub).await.unwrap();
    let (port, token) = hub.public_page();
    std::fs::write(root.join("a.oldnote"), "one").unwrap();
    let delete = json!({"path": "a.oldnote"});
    let (status, _) = ask(port, &token, "POST", "/api/oldnote/home/delete", delete).await;
    assert_eq!(status, 404);
    assert!(root.join("a.oldnote").exists());
    assert!(canvas_engine::files::offers(&hub).is_empty());
}

#[tokio::test]
async fn a_list_from_someone_else_moves_nothing_out_of_the_project() {
    let (root, port, token) = project("escape").await;
    let away = support::temp_dir("away");
    let mut lists = vec![json!(["../stolen.note"]), json!([away.join("stolen.note")])];
    if cfg!(unix) {
        #[cfg(unix)]
        std::os::unix::fs::symlink(&away, root.join("link")).unwrap();
        lists.push(json!(["link/new/stolen.note"]));
    }
    for (i, list) in lists.into_iter().enumerate() {
        let id = format!("planted{i}");
        let folder = root.join(".canvas-engine/deleted").join(&id);
        std::fs::create_dir_all(folder.join("files/link/new")).unwrap();
        std::fs::write(folder.join("stolen.note"), "x").unwrap();
        std::fs::write(folder.join("files/link/new/stolen.note"), "x").unwrap();
        let about = json!({"kind": "note", "path": "a.note", "title": "A", "at": 1});
        std::fs::write(folder.join("about.json"), about.to_string()).unwrap();
        std::fs::write(folder.join("moved.json"), list.to_string()).unwrap();
        let (status, why) = ask(port, &token, "POST", "/api/home/restore", json!({"id": id})).await;
        assert_eq!(status, 409, "{list}");
        assert!(why.contains("outside the project"), "{why}");
    }
    assert!(!root.parent().unwrap().join("stolen.note").exists());
    assert!(std::fs::read_dir(&away).unwrap().next().is_none());
}

#[tokio::test]
async fn documents_in_a_deleted_folder_go_with_it_unless_a_page_shows_one() {
    let root = support::temp_dir("inside");
    let engine = support::engine(&root, &["note"]);
    start(&engine).await.unwrap();
    let (port, token) = engine.public_page();
    // A folder that is a note's by name, with notes of its own in it.
    std::fs::create_dir(root.join("all.note")).unwrap();
    std::fs::write(root.join("all.note/in.note"), "one").unwrap();
    std::fs::write(root.join("beside.note"), "two").unwrap();
    let inside = engine.docs.open("note:all.note/in.note").await.unwrap();
    engine.docs.open("note:beside.note").await.unwrap();
    let deleted = root.join("deleted");
    let shown = inside.page();
    let why = engine.docs.take_away("note:all.note", &deleted).await.unwrap_err();
    assert_eq!(why.to_string(), "a page still shows it");
    assert!(engine.docs.get("note:all.note/in.note").is_some());
    drop((shown, inside));
    engine.docs.take_away("note:all.note", &deleted).await.unwrap();
    assert_eq!(engine.docs.keys(), ["note:beside.note"]);
    engine.docs.flush_all().await;
    assert!(!root.join("all.note").exists());

    // A canvas that follows a document is no page.
    let beside = engine.docs.open("note:beside.note").await.unwrap();
    let _follows = beside.subscribe();
    drop(beside);
    engine.docs.take_away("note:beside.note", &deleted).await.unwrap();

    // What the canvas says is not its own stays, whatever its name.
    std::fs::create_dir(root.join("theirs.note")).unwrap();
    for what in ["delete", "copy"] {
        let path = format!("/api/note/home/{what}");
        let (status, _) = ask(port, &token, "POST", &path, json!({"path": "theirs.note"})).await;
        assert_eq!(status, 404);
    }
    assert!(root.join("theirs.note").exists());
}

#[tokio::test]
async fn a_new_file_gets_a_free_name_from_its_title() {
    let root = support::temp_dir("files-names");
    let engine = support::engine(&root, &["note"]);
    let place = |folder: &str, title: &str, ending: &str| {
        canvas_engine::place_for(&engine, "note", folder, title, "note", ending)
    };
    assert_eq!(place("", "Q3 review: what's next?", ".note"), "q3-review-what-s-next.note");
    assert_eq!(place("team", "Überblick 設計", ".note"), "team/überblick-設計.note");
    assert_eq!(place("", " ../ ", ".note"), "note.note");
    // Nothing would be found in a folder of that name, but a file can have it.
    assert_eq!(place("", "Build", ""), "note-build");
    assert_eq!(place("", "Build", ".note"), "build.note");
    std::fs::write(root.join("plan.note"), "Plan").unwrap();
    assert_eq!(place("", "Plan", ".note"), "plan-2.note");
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn a_file_of_another_program_is_brought_in_through_the_hub() {
    let (root, port, token) = project("bring").await;
    let list: Value =
        serde_json::from_str(&ask(port, &token, "GET", "/api/home/files", json!({})).await.1)
            .unwrap();
    let kind = |name: &str| {
        list["kinds"].as_array().unwrap().iter().find(|kind| kind["kind"] == name).unwrap().clone()
    };
    assert_eq!(kind("note")["brings"], Value::Null);
    let brings = json!({"one": "a text file", "endings": [".txt", ".text"], "largest": 1 << 20});
    assert_eq!(kind("memo")["brings"], brings);

    // The name of a file can come with folders, and in capitals.
    let at = "/api/memo/home/bring?name=C%3A%5Cmine%5CCosts.TXT";
    let made = done(port, &token, at, json!({"a": 1})).await;
    let notes = json!(["Its colors did not come along."]);
    let href = "/k/memo/?doc=memo:costs.memo";
    assert_eq!(made, json!({"path": "costs.memo", "href": href, "notes": notes}));
    assert_eq!(read(&root, "costs.memo"), r#"{"a":1}"#);

    let large = json!("x".repeat(1 << 20));
    for (at, body, why) in [
        ("memo/home/bring?name=a.pdf", json!(1), "it is not a text file (.txt or .text)."),
        ("memo/home/bring", json!(1), "it is not a text file (.txt or .text)."),
        ("memo/home/bring?name=a.txt", large, "it is larger than 1 MB."),
        ("note/home/bring?name=a.txt", json!(1), "this canvas opens no other files here yet."),
    ] {
        let (status, said) = ask(port, &token, "POST", &format!("/api/{at}"), body).await;
        assert_eq!((status, said), (409, format!("It was not opened: {why}")));
    }
}

/// Sends a file for Claude to work from, and gives the status with the answer.
async fn give(port: u16, token: &str, query: &str, body: Value) -> (u16, Value) {
    let (status, said) =
        ask(port, token, "POST", &format!("/api/home/context?{query}"), body).await;
    (status, serde_json::from_str(&said).unwrap_or(Value::String(said)))
}

#[tokio::test]
async fn what_claude_works_from_is_stored_and_named_in_the_request() {
    let (root, port, token) = project("context").await;
    let give = async |query: &str| give(port, &token, query, json!("x")).await;
    let begun = done(port, &token, "/api/memo/home/begin", json!({"title": "Q3 plan"})).await;
    let folder = ".canvas-engine/context/q3-plan";
    let (status, first) = give("name=Brief.txt&of=team/q3-plan.memo").await;
    assert_eq!(
        (status, &first),
        (200, &json!({"path": format!("{folder}/Brief.txt"), "folder": folder}))
    );
    assert_eq!(read(&root, first["path"].as_str().unwrap()), r#""x""#);
    assert_eq!(read(&root, ".canvas-engine/.gitignore"), "*\n");

    // Two of one name, also where only the letters' case differs, which is one name on Windows.
    let (_, second) = give(&format!("name=Brief.txt&folder={folder}")).await;
    assert_eq!(second["path"], format!("{folder}/Brief-2.txt"));
    let (_, third) = give(&format!("name=brief.TXT&folder={folder}")).await;
    let other = if cfg!(windows) { "brief-3.TXT" } else { "brief.TXT" };
    let paths = [&first, &second, &third].map(|made| made["path"].clone());
    assert_eq!(paths[2], format!("{folder}/{other}"));
    let (_, bad) = give(&format!("name=nul.txt&folder={folder}")).await;
    assert_eq!(bad["path"], format!("{folder}/given-nul.txt"));

    // Another file of that name has a folder of its own, and one can stay in the project.
    assert_eq!(give("name=a.txt&of=q3-plan.memo").await.1["folder"], format!("{folder}-2"));
    let (_, kept) = give("name=a.txt&of=q3-plan.memo&keep=true").await;
    assert_eq!(kept["path"], "sources/q3-plan/a.txt");

    let request = json!({
        "text": "Keep it short", "begins": true, "files": paths,
        "file": {"kind": "memo", "path": begun["path"], "title": "Q3 plan"},
    });
    done(port, &token, "/api/home/ask", request).await;
    let (_, asks) = ask(port, &token, "GET", "/api/home/asks", json!(null)).await;
    let asks: Value = serde_json::from_str(&asks).unwrap();
    // No Claude listens, and the page of the new file says so.
    assert_eq!(
        (&asks["asks"][0]["state"], &asks["asks"][0]["begins"]),
        (&json!("away"), &json!(true))
    );
    let id = json!({"id": asks["asks"][0]["id"]});
    done(port, &token, "/api/home/ask/again", id).await;

    let claude = canvas_engine::process::Process::claude().unwrap();
    let mut hook = canvas_engine::asks::Listening::new(&root, &claude, &json!({}));
    let told = hook.heard().unwrap();
    for path in &paths {
        assert!(told.contains(&format!("- `{}`", path.as_str().unwrap())), "{told}");
    }
}

#[tokio::test]
async fn what_cannot_be_stored_or_told_is_refused_in_plain_words() {
    let (root, port, token) = project("context-refused").await;
    let large = json!("x".repeat(50 << 20));
    let (status, why) = give(port, &token, "name=film.mov&of=a.memo", large).await;
    assert_eq!((status, why), (409, json!("“film.mov” was not stored: it is larger than 50 MB.")));
    for folder in
        ["../out", "sources/a", ".canvas-engine/context/../..", ".canvas-engine/context/a", ""]
    {
        let (status, why) =
            give(port, &token, &format!("name=a.txt&folder={folder}"), json!(1)).await;
        assert_eq!(status, 410, "{folder}: {why}");
    }
    std::fs::write(root.join("a.txt"), "").unwrap();
    std::fs::write(root.join(".env"), "").unwrap();
    for path in
        ["../a.txt", "/a.txt", "", ".env", "gone.txt", ".canvas-engine/context/gone", "a\n.txt"]
    {
        let request = json!({"text": "Go", "files": [path]});
        let (status, why) = ask(port, &token, "POST", "/api/home/ask", request).await;
        let gone = if path.ends_with("gone.txt") || path.ends_with("gone") { 410 } else { 409 };
        assert!(status == gone && why.contains("It was not sent: "), "{path}: {why}");
        if gone == 410 {
            let said: Value = serde_json::from_str(&why).unwrap();
            assert_eq!(said["gone"], json!([path]));
        }
    }
    let many = json!({"text": "Go", "files": vec!["a.txt"; 21]});
    assert_eq!(ask(port, &token, "POST", "/api/home/ask", many).await.0, 409);
    done(port, &token, "/api/home/ask", json!({"text": "Go", "files": ["a.txt"]})).await;

    #[cfg(unix)]
    {
        let outside = support::temp_dir("context-outside");
        std::os::unix::fs::symlink(&outside, root.join("sources")).unwrap();
        let (status, why) = give(port, &token, "name=a.txt&of=a.memo&keep=true", json!(1)).await;
        assert_eq!(status, 409, "{why}");
        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
    }
    let (status, _) = ask(port, "old", "POST", "/api/home/context?name=a.txt", json!(1)).await;
    assert_eq!(status, 401);
}
