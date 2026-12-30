//! Pages that show inside a conversation, in the apps that can (the MCP Apps extension, version
//! 2026-01-26). The app reads such a page as a resource of this server and shows it in a frame of its
//! own beside the call of a tool. The page has no network there: what it shows, it asks for through
//! the app, by calling tools.
//!
//! A module lists its pages in [`Module::views`](crate::Module::views) and names one in the tools that
//! open it ([`ToolSpec::opens`](crate::ToolSpec::opens)). Tools that only the page calls are
//! [`ToolSpec::for_view`](crate::ToolSpec::for_view). A client that shows no pages hears of none of them.

use std::collections::HashMap;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::Engine;

/// The name of the extension, as a client gives it when it can show pages.
pub const EXTENSION: &str = "io.modelcontextprotocol/ui";
/// What such a page is served as.
pub const MIME: &str = "text/html;profile=mcp-app";

/// One page for the inside of a conversation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewSpec {
    /// Its name in addresses, such as `workbook`.
    pub id: String,
    /// What people see it called.
    pub title: String,
    pub description: String,
    /// The file in the folder of the canvas page. It holds everything it needs, since it can load
    /// nothing else.
    pub file: String,
}

impl ViewSpec {
    pub fn new(id: &str, title: &str, description: &str, file: &str) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            description: description.into(),
            file: file.into(),
        }
    }
}

/// Whether the client of an `initialize` request shows pages.
pub(crate) fn shown_by(params: &Value) -> bool {
    let offered = &params["capabilities"]["extensions"][EXTENSION]["mimeTypes"];
    offered.as_array().is_some_and(|types| types.iter().any(|one| one == MIME))
}

/// The page of a view as it is on disk now.
fn read(engine: &Engine, view: &ViewSpec) -> Option<String> {
    std::fs::read_to_string(engine.config.web_dir.as_ref()?.join(&view.file)).ok()
}

fn all(engine: &Engine) -> Vec<ViewSpec> {
    engine.modules.iter().flat_map(|module| module.views()).collect()
}

/// The address of a view. It changes with the page, as clients keep a page by its address.
fn address(engine: &Engine, view: &ViewSpec, html: &str) -> String {
    let hash = Sha256::digest(html.as_bytes());
    let hash: String = hash.iter().take(6).map(|byte| format!("{byte:02x}")).collect();
    format!("ui://{}/{hash}/{}.html", engine.config.name, view.id)
}

/// The addresses of the views that are there, by their ids.
pub(crate) fn addresses(engine: &Engine) -> HashMap<String, String> {
    let there = all(engine).into_iter().filter_map(|view| {
        let html = read(engine, &view)?;
        Some((view.id.clone(), address(engine, &view, &html)))
    });
    there.collect()
}

pub(crate) fn list(engine: &Engine) -> Value {
    let views = all(engine).into_iter().filter_map(|view| {
        let html = read(engine, &view)?;
        Some(json!({
            "uri": address(engine, &view, &html),
            "name": view.id,
            "title": view.title,
            "description": view.description,
            "mimeType": MIME,
            "_meta": meta(),
        }))
    });
    json!({ "resources": views.collect::<Vec<_>>() })
}

/// What a client has to know before it shows a page. Without `csp` nothing can be loaded from
/// anywhere.
fn meta() -> Value {
    json!({ "ui": {
        "prefersBorder": true,
        "permissions": { "clipboardWrite": {} },
        "availableDisplayModes": ["inline", "fullscreen"],
    } })
}

/// Answers `resources/read`. An address from before the page changed gets the page as it is now, since
/// a conversation can be older than an update.
pub(crate) fn read_resource(engine: &Engine, params: &Value) -> Result<Value, (i64, String)> {
    let uri = params["uri"].as_str().unwrap_or_default();
    let missing = || (-32002, format!("There is no resource at `{uri}`."));
    let id = uri
        .strip_prefix("ui://")
        .and_then(|rest| rest.strip_prefix(engine.config.name.as_str()))
        .and_then(|rest| rest.strip_prefix('/'))
        .and_then(|rest| rest.rsplit('/').next())
        .and_then(|file| file.strip_suffix(".html"))
        .ok_or_else(missing)?;
    let view = all(engine).into_iter().find(|view| view.id == id).ok_or_else(missing)?;
    let html = read(engine, &view).ok_or_else(missing)?;
    Ok(json!({ "contents": [{ "uri": uri, "mimeType": MIME, "text": html, "_meta": meta() }] }))
}
