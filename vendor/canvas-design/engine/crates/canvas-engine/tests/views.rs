//! Pages inside a conversation, as an app that shows them asks for them.

mod support;

use std::sync::Arc;

use canvas_engine::Engine;
use canvas_engine::views::{EXTENSION, MIME};
use serde_json::{Value, json};

async fn ask(engine: &Arc<Engine>, method: &str, params: Value) -> Value {
    let message = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
    canvas_engine::mcp::handle(engine, message).await.unwrap()
}

/// Connects as a client that shows pages of these types.
async fn connect(engine: &Arc<Engine>, types: &[&str]) -> Value {
    let extensions = json!({ EXTENSION: { "mimeTypes": types } });
    let params =
        json!({ "protocolVersion": "2025-11-25", "capabilities": { "extensions": extensions } });
    ask(engine, "initialize", params).await["result"]["capabilities"].clone()
}

async fn tool(engine: &Arc<Engine>, name: &str) -> Option<Value> {
    let listed = ask(engine, "tools/list", json!({})).await;
    let tools = listed["result"]["tools"].as_array().unwrap().clone();
    tools.into_iter().find(|tool| tool["name"] == name)
}

fn with_view(name: &str) -> (Arc<Engine>, std::path::PathBuf) {
    let engine = support::engine(&support::temp_dir(name), &["note"]);
    let page = engine.config.web_dir.as_ref().unwrap().join("view.html");
    std::fs::write(&page, "<p>first</p>").unwrap();
    (engine, page)
}

#[tokio::test]
async fn a_client_that_shows_pages_gets_them_and_their_tools() {
    let (engine, page) = with_view("views");
    let can = connect(&engine, &[MIME]).await;
    assert_eq!(can["resources"], json!({ "listChanged": false }));
    assert_eq!(can["extensions"][EXTENSION], json!({}));

    let listed = ask(&engine, "resources/list", json!({})).await["result"]["resources"].clone();
    let address = listed[0]["uri"].as_str().unwrap().to_string();
    assert!(address.starts_with("ui://test-canvas/") && address.ends_with("/note.html"));
    assert_eq!(listed[0]["mimeType"], MIME);
    let show = tool(&engine, "note_show").await.unwrap();
    assert_eq!(show["_meta"]["ui"], json!({ "resourceUri": address }));
    assert_eq!(show["_meta"]["ui/resourceUri"], address);
    let peek = tool(&engine, "note_peek").await.unwrap();
    assert_eq!(peek["_meta"], json!({ "ui": { "visibility": ["app"] } }));
    assert_eq!(tool(&engine, "note_read").await.unwrap().get("_meta"), None);

    let read = ask(&engine, "resources/read", json!({ "uri": address })).await;
    let read = &read["result"]["contents"][0];
    assert_eq!((&read["text"], &read["mimeType"]), (&json!("<p>first</p>"), &json!(MIME)));
    assert_eq!(read["uri"], address);
    assert_eq!(read["_meta"]["ui"].get("csp"), None, "nothing is loaded from anywhere");

    // An update gives it another address, and the one from before still opens it.
    std::fs::write(page, "<p>second</p>").unwrap();
    let now = tool(&engine, "note_show").await.unwrap();
    assert_ne!(now["_meta"]["ui"]["resourceUri"], address);
    let read = ask(&engine, "resources/read", json!({ "uri": address })).await;
    assert_eq!(read["result"]["contents"][0]["text"], "<p>second</p>");
}

#[tokio::test]
async fn another_client_hears_nothing_of_them() {
    let (engine, _) = with_view("no-views");
    for types in [&[][..], &["text/html"]] {
        let can = connect(&engine, types).await;
        assert_eq!(can, json!({ "tools": { "listChanged": false } }));
        assert!(tool(&engine, "note_show").await.is_none());
        assert!(tool(&engine, "note_peek").await.is_none());
        assert!(tool(&engine, "note_read").await.is_some());
        let listed = ask(&engine, "resources/list", json!({})).await;
        assert_eq!(listed["result"]["resources"], json!([]));
    }
}

#[tokio::test]
async fn a_build_without_the_page_leaves_its_tools_out() {
    let (engine, page) = with_view("gone-view");
    std::fs::remove_file(page).unwrap();
    connect(&engine, &[MIME]).await;
    assert!(tool(&engine, "note_show").await.is_none());
    assert!(tool(&engine, "note_peek").await.is_none());
}

#[tokio::test]
async fn only_the_views_can_be_read() {
    let (engine, _) = with_view("only-views");
    connect(&engine, &[MIME]).await;
    for uri in [
        "ui://test-canvas/x/other.html",
        "ui://other-canvas/x/note.html",
        "ui://test-canvas/../index.html",
        "ui://test-canvasnote.html",
        "file:///etc/passwd",
        "",
    ] {
        let read = ask(&engine, "resources/read", json!({ "uri": uri })).await;
        assert_eq!(read["error"]["code"], -32002, "{uri}");
    }
}
