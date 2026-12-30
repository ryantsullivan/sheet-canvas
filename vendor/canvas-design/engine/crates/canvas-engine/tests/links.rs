//! Which files use a file, asked of every canvas, and placing a part of one in another.

mod support;

use std::path::{Path, PathBuf};

use canvas_engine::hub::{Role, read_hub, start, start_spoke_for_test};
use serde_json::{Value, json};
use support::{ask, get};

async fn project(name: &str, kinds: [&'static str; 2]) -> (PathBuf, u16, String) {
    let root = support::temp_dir(name);
    let hub = support::engine(&root, &[kinds[0]]);
    assert_eq!(start(&hub).await.unwrap(), Role::Hub);
    let spoke = support::engine(&root, &[kinds[1]]);
    let info = read_hub(&root).unwrap();
    assert_eq!(start_spoke_for_test(&spoke, info).await.unwrap(), Role::Spoke);
    let (port, token) = hub.public_page();
    // They run until the test ends.
    std::mem::forget((hub, spoke));
    (root, port, token)
}

fn write(root: &Path, path: &str, text: &str) {
    let file = root.join(path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, text).unwrap();
}

async fn used(port: u16, token: &str, kind: &str, path: &str) -> Value {
    let cookie = format!("canvas_token_{port}={token}");
    let address = format!("/api/home/used?kind={kind}&path={path}");
    let (status, answer) = get(port, &address, &[("Cookie", &cookie)]).await;
    assert_eq!(status, 200, "{answer}");
    serde_json::from_str(answer.split_once("\r\n\r\n").unwrap().1).unwrap()
}

#[tokio::test]
async fn every_place_that_uses_a_file_is_found_through_the_hub() {
    let (root, port, token) = project("used", ["note", "memo"]).await;
    write(&root, "team/costs.note", "Costs\n[[note:team/costs.note]]");
    write(&root, "a.memo", "Launch\n[[note:team/costs.note#l1]]\n[[note:team/costs.note#l9]]");
    write(&root, "team/b.note", "Memo\n(costs.note)\n(./costs.note)\n(costs.note.old)");
    write(&root, "c.note", "[[memo:team/costs.note]]\n(team/costs.note)");
    write(&root, "other.note", "Nothing\n(https://a.example/team/costs.note)");
    let place = |href: &str, n: u32, how: &str| json!({"href": format!("{href}&at=l{n}"), "where": format!("line {n}"), "how": how});
    let mut named = place("/k/memo/?doc=memo:a.memo", 2, "shows");
    named["part"] = json!("The first line");
    let (b, c) = ("/k/note/?doc=note:team/b.note", "/k/note/?doc=note:c.note");
    let answer = used(port, &token, "note", "team/costs.note").await;
    assert_eq!(answer["unread"], json!([]));
    let mut files = answer["used"].as_array().unwrap().clone();
    files.sort_by_key(|file| file["path"].to_string());
    assert_eq!(
        files,
        [
            json!({"kind": "memo", "path": "a.memo", "title": "Launch",
                "places": [named, place("/k/memo/?doc=memo:a.memo", 3, "shows")]}),
            json!({"kind": "note", "path": "c.note", "title": "[[memo:team/costs.note]]",
                "places": [place(c, 2, "links")]}),
            json!({"kind": "note", "path": "team/b.note", "title": "Memo",
                "places": [place(b, 2, "links"), place(b, 3, "links")]}),
        ]
    );
    // It is read again each time.
    std::fs::remove_file(root.join("a.memo")).unwrap();
    write(&root, "team/b.note", "Memo");
    let answer = used(port, &token, "note", "team/costs.note").await;
    assert_eq!(answer["used"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn files_that_could_not_be_looked_into_are_counted() {
    let (root, port, token) = project("unread", ["note", "plain"]).await;
    write(&root, "a.note", "A");
    write(&root, "b.plain", "[[note:a.note]]");
    write(&root, "bad.note", "panic");
    write(&root, "x.deck/deck.json", "{}");
    write(&root, "y.deck/deck.json", "{}");
    let answer = used(port, &token, "note", "a.note").await;
    assert_eq!(answer["used"], json!([]));
    let mut unread = answer["unread"].as_array().unwrap().clone();
    unread.sort_by_key(|one| one["kind"].to_string());
    let counted = [("deck", 2), ("note", 1), ("plain", 1)];
    assert_eq!(unread, counted.map(|(kind, count)| json!({"kind": kind, "count": count})));
}

#[tokio::test]
async fn a_part_of_a_file_is_placed_in_another_and_is_then_used_there() {
    let (root, port, token) = project("place", ["note", "memo"]).await;
    write(&root, "costs.note", "Costs");
    write(&root, "plan.memo", "Plan");
    let block = |path: &str, src: &str| json!({"path": path, "block": {"kind": "note", "src": src, "view": "l1"}});
    let place = async |kind: &str, body| {
        ask(port, &token, "POST", &format!("/api/{kind}/home/place"), body).await
    };
    let (status, answer) = place("memo", block("plan.memo", "costs.note")).await;
    assert_eq!(status, 200, "{answer}");
    let answer: Value = serde_json::from_str(&answer).unwrap();
    assert_eq!(answer, json!({"href": "/k/memo/?doc=memo:plan.memo&at=l2"}));
    let text = std::fs::read_to_string(root.join("plan.memo")).unwrap();
    assert_eq!(text, "Plan\n[[note:costs.note#l1]]");
    let answer = used(port, &token, "note", "costs.note").await;
    assert_eq!(answer["used"][0]["path"], "plan.memo");

    write(&root, "empty.note", "hidden");
    write(&root, "merge.note", "<<<<<<< ours");
    for (kind, body, why) in [
        (
            "note",
            block("costs.note", "costs.note"),
            "It was not placed: a file cannot show itself.",
        ),
        (
            "memo",
            block("plan.memo", "empty.note"),
            "It was not placed. It has nothing to show yet.",
        ),
        (
            "memo",
            block("plan.memo", "../costs.note"),
            "It was not placed: there is no such file in this project.",
        ),
        (
            "note",
            block("merge.note", "costs.note"),
            "It was not placed. It has both sides of a merge in it.",
        ),
    ] {
        assert_eq!(place(kind, body).await, (409, why.to_string()));
    }
    let (status, _) = place("memo", block("gone.memo", "costs.note")).await;
    assert_eq!(status, 404);
    assert_eq!(std::fs::read_to_string(root.join("plan.memo")).unwrap(), text);
}

#[tokio::test]
async fn a_canvas_that_holds_nothing_says_so() {
    let (root, port, token) = project("holds", ["note", "plain"]).await;
    write(&root, "a.note", "A");
    write(&root, "b.plain", "B");
    let body = json!({"path": "b.plain", "block": {"kind": "note", "src": "a.note"}});
    let (status, why) = ask(port, &token, "POST", "/api/plain/home/place", body).await;
    assert_eq!((status, why.starts_with("It was not placed")), (409, true), "{why}");
    let (_, list) =
        get(port, "/api/home/files", &[("Cookie", &format!("canvas_token_{port}={token}"))]).await;
    let list: Value = serde_json::from_str(list.split_once("\r\n\r\n").unwrap().1).unwrap();
    let holds = |kind: &str| {
        list["kinds"].as_array().unwrap().iter().find(|k| k["kind"] == kind).unwrap()["canHold"]
            .clone()
    };
    assert_eq!(
        (holds("note"), holds("plain"), holds("deck")),
        (json!(true), json!(false), json!(false))
    );
    let file = &list["files"].as_array().unwrap()[0];
    assert!(file["can"].as_array().unwrap().contains(&json!("place")), "{file}");
}
