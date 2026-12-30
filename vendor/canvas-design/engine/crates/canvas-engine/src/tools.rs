//! The contract between the engine and a canvas module.

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::{Value, json};

use crate::Engine;

/// One MCP tool a module offers.
#[derive(Clone, Debug)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    /// A JSON Schema object for the arguments.
    pub input_schema: Value,
    /// True for a tool that only reads, so a client may run it without asking.
    pub read_only: bool,
    /// What people see it called.
    pub title: Option<String>,
    /// What else a client may know of it. What is not set is not sent, and a client then expects the
    /// worst.
    pub hints: Hints,
    /// The page that shows its answer in the conversation, by the id of a
    /// [`ViewSpec`](crate::ViewSpec). A client that shows no pages does not hear of the tool.
    pub view: Option<String>,
    /// Whether only such a page calls it, and the model never sees it.
    pub view_only: bool,
}

/// Hints of the protocol about a tool.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Hints {
    /// Whether it can delete or overwrite something, rather than only add.
    pub destructive: Option<bool>,
    /// Whether calling it again with the same arguments changes nothing more.
    pub idempotent: Option<bool>,
    /// Whether it reaches things outside this project, such as the web.
    pub open_world: Option<bool>,
}

impl ToolSpec {
    pub fn new(name: &str, description: &str, input_schema: Value) -> Self {
        Self {
            name: name.to_string(),
            description: description.to_string(),
            input_schema,
            read_only: false,
            title: None,
            hints: Hints::default(),
            view: None,
            view_only: false,
        }
    }

    /// What is wrong with the arguments of a call, in a sentence for Claude, or nothing. A module asks
    /// before it does what the call says. An argument that is missing is for the tool to miss.
    pub fn problem(&self, args: &Value) -> Option<String> {
        crate::args::problem(&self.input_schema, args)
    }

    pub fn titled(mut self, title: &str) -> Self {
        self.title = Some(title.to_string());
        self
    }

    pub fn with_hints(mut self, hints: Hints) -> Self {
        self.hints = hints;
        self
    }

    /// A tool whose answer a page shows in the conversation. It is only offered to a client that can
    /// show it.
    pub fn opens(mut self, view: &str) -> Self {
        self.view = Some(view.to_string());
        self
    }

    /// A tool for the pages in a conversation, which the model does not see.
    pub fn for_view(mut self) -> Self {
        self.view_only = true;
        self
    }

    pub fn read_only(mut self) -> Self {
        self.read_only = true;
        self
    }

    /// The tool as a client lists it, or nothing when it is of no use to this one. `views` has the
    /// addresses of the pages that the client can show, by their ids.
    pub(crate) fn listed(&self, views: Option<&HashMap<String, String>>) -> Option<Value> {
        let mut tool = self.to_json();
        if self.view.is_none() && !self.view_only {
            return Some(tool);
        }
        let views = views.filter(|views| !views.is_empty())?;
        let mut ui = json!({});
        if self.view_only {
            ui["visibility"] = json!(["app"]);
        }
        if let Some(view) = &self.view {
            let address = views.get(view)?;
            ui["resourceUri"] = json!(address);
            // What clients from before the first stable version read.
            tool["_meta"]["ui/resourceUri"] = json!(address);
        }
        tool["_meta"]["ui"] = ui;
        Some(tool)
    }

    pub(crate) fn to_json(&self) -> Value {
        let mut tool = json!({
            "name": self.name,
            "description": self.description,
            "inputSchema": self.input_schema,
            "annotations": { "readOnlyHint": self.read_only },
        });
        if let Some(title) = &self.title {
            tool["title"] = json!(title);
        }
        for (name, hint) in [
            ("destructiveHint", self.hints.destructive),
            ("idempotentHint", self.hints.idempotent),
            ("openWorldHint", self.hints.open_world),
        ] {
            if let Some(hint) = hint {
                tool["annotations"][name] = json!(hint);
            }
        }
        tool
    }
}

/// One part of a tool's answer.
#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    Text(String),
    /// A PNG picture.
    Png(Vec<u8>),
}

/// A tool's answer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ToolOutput {
    pub content: Vec<Content>,
    /// Optional machine-readable result, sent as `structuredContent`.
    pub structured: Option<Value>,
}

impl ToolOutput {
    pub fn text(text: impl Into<String>) -> Self {
        Self { content: vec![Content::Text(text.into())], structured: None }
    }

    /// A JSON value, sent both as pretty text (for the model) and as structured content.
    pub fn json(value: Value) -> Self {
        let text = serde_json::to_string_pretty(&value).unwrap_or_default();
        Self { content: vec![Content::Text(text)], structured: Some(value) }
    }

    pub fn with_png(mut self, png: Vec<u8>) -> Self {
        self.content.push(Content::Png(png));
        self
    }

    pub(crate) fn to_json(&self, is_error: bool) -> Value {
        use base64::Engine as _;
        let content: Vec<Value> = self
            .content
            .iter()
            .map(|c| match c {
                Content::Text(t) => json!({ "type": "text", "text": t }),
                Content::Png(bytes) => json!({
                    "type": "image",
                    "mimeType": "image/png",
                    "data": base64::engine::general_purpose::STANDARD.encode(bytes),
                }),
            })
            .collect();
        let mut out = json!({ "content": content, "isError": is_error });
        if let Some(s) = &self.structured {
            out["structuredContent"] = s.clone();
        }
        out
    }
}

/// A tool call that could not be done. The message goes back to the model, so write it as a plain
/// sentence that says what to do instead.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolError(pub String);

impl ToolError {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl std::fmt::Display for ToolError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ToolError {}

impl From<anyhow::Error> for ToolError {
    fn from(err: anyhow::Error) -> Self {
        Self(format!("{err:#}"))
    }
}

/// A canvas plugged into the engine. Each module owns one kind of file (decks, docs, sheets,
/// designs or motion clips), and an engine may hold several modules, so one window can open
/// different kinds of file side by side and one file can embed a live block from another kind.
#[async_trait::async_trait]
pub trait Module: Send + Sync + 'static {
    /// The kind of document, such as `deck`. Document keys start with it (`deck:decks/q1.deck`),
    /// embeds name it, and the module's HTTP routes live under `/api/<kind>`.
    fn kind(&self) -> &'static str;

    /// True when the file or folder at `path` (relative to the project) is one of this module's
    /// documents.
    fn owns(&self, path: &str) -> bool;

    /// How this module's documents load from and save to disk.
    fn persist(&self) -> Arc<dyn crate::Persist>;

    /// The tools this module offers, in the order they should be listed. Tool names must be unique
    /// across the engine's modules, so prefix them when two canvases share an engine.
    fn tools(&self) -> Vec<ToolSpec>;

    /// The pages this module shows inside a conversation. See [`crate::views`]. None by default.
    fn views(&self) -> Vec<crate::ViewSpec> {
        Vec::new()
    }

    /// Answer one tool call. `args` is the call's `arguments` object (an empty object when none).
    async fn call(
        &self,
        engine: &Arc<Engine>,
        name: &str,
        args: Value,
    ) -> Result<ToolOutput, ToolError>;

    /// Draw a block of one of this module's documents for another canvas to embed: a sheet's
    /// range or chart in a doc or deck, a design artboard or motion clip on a slide. See
    /// [`crate::embed`] for the contract. The default offers no embeds.
    async fn embed(
        &self,
        _engine: &Arc<Engine>,
        request: &crate::embed::EmbedRequest,
    ) -> Result<crate::embed::EmbedView, ToolError> {
        Err(ToolError::new(format!(
            "The {} canvas does not offer embeds yet, so `{}` cannot be shown here.",
            self.kind(),
            request.src
        )))
    }

    /// The views of a document that can be embedded, for a picker: a sheet's named ranges and
    /// charts, a design's artboards. The default lists none.
    async fn embed_views(
        &self,
        _engine: &Arc<Engine>,
        _src: &str,
    ) -> Result<Vec<crate::embed::EmbedOption>, ToolError> {
        Ok(Vec::new())
    }

    /// What the home page of all files asks this canvas, when it answers for its files. Without it they
    /// are listed by name only. See [`crate::files`].
    fn files(&self) -> Option<&dyn crate::files::Files> {
        None
    }

    /// Origins whose pages this module's page can show in a frame, such as `http://127.0.0.1:4500`.
    /// Content that is not trusted belongs on an origin of its own, where it can reach neither the
    /// page nor its token: the module serves it from a port of its own. None by default.
    fn frame_origins(&self) -> Vec<String> {
        Vec::new()
    }

    /// The engine serves its page now, and is about to answer the client.
    async fn start(&self, _engine: &Arc<Engine>) {}

    /// The engine is about to stop, and has saved every document. Take away what says that it runs. An
    /// engine can stop before `start` was called or has ended.
    async fn stop(&self, _engine: &Arc<Engine>) {}

    /// Routes added under `/api/<kind>`, behind the engine's token, Host and Origin checks.
    fn routes(&self, _engine: Arc<Engine>) -> axum::Router {
        axum::Router::new()
    }
}

/// Read a required string argument.
pub fn arg_str<'a>(args: &'a Value, key: &str) -> Result<&'a str, ToolError> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| ToolError::new(format!("`{key}` is required and must be a string.")))
}

/// Read an optional string argument.
pub fn arg_opt_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str)
}
