//! The smallest canvas: plain-text `*.note` files. CI builds it as a static binary and runs
//! `--self-check` with networking switched off, which proves the engine starts, binds loopback
//! and answers without fetching anything.

use std::path::PathBuf;
use std::sync::Arc;

use canvas_engine::yrs::{Doc, GetString, Text, Transact};
use canvas_engine::{
    Engine, EngineConfig, Fonts, Module, Persist, ToolError, ToolOutput, ToolSpec,
};
use serde_json::{Value, json};

struct Notes(PathBuf);

impl Persist for Notes {
    fn load(&self, key: &str, doc: &Doc) -> anyhow::Result<()> {
        let text = std::fs::read_to_string(self.0.join(key)).unwrap_or_default();
        doc.get_or_insert_text("body").insert(&mut doc.transact_mut(), 0, &text);
        Ok(())
    }
    fn save(&self, key: &str, doc: &Doc) -> anyhow::Result<Vec<PathBuf>> {
        let text = doc.get_or_insert_text("body").get_string(&doc.transact());
        let path = self.0.join(key);
        canvas_engine::docs::write_if_changed(&path, text.as_bytes())?;
        Ok(vec![path])
    }
    fn watch_paths(&self, key: &str) -> Vec<PathBuf> {
        vec![self.0.join(key)]
    }
    fn merge_from_disk(&self, _key: &str, _doc: &Doc, _changed: &[PathBuf]) -> anyhow::Result<()> {
        Ok(())
    }
}

struct NotesModule(PathBuf);

#[canvas_engine::async_trait]
impl Module for NotesModule {
    fn kind(&self) -> &'static str {
        "note"
    }
    fn owns(&self, path: &str) -> bool {
        path.ends_with(".note")
    }
    fn persist(&self) -> Arc<dyn Persist> {
        Arc::new(Notes(self.0.clone()))
    }
    fn tools(&self) -> Vec<ToolSpec> {
        vec![ToolSpec::new(
            "open_note",
            "Open a note and get its canvas link.",
            json!({"type":"object","properties":{"path":{"type":"string"}},"required":["path"]}),
        )]
    }
    async fn call(
        &self,
        engine: &Arc<Engine>,
        _name: &str,
        args: Value,
    ) -> Result<ToolOutput, ToolError> {
        let path = canvas_engine::tools::arg_str(&args, "path")?;
        let key = canvas_engine::doc_key("note", path);
        engine.docs.open(&key).await?;
        Ok(ToolOutput::text(engine.link(&format!("doc={}", canvas_engine::encode_query(&key)))))
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let config = EngineConfig::from_env("notes-canvas", env!("CARGO_PKG_VERSION"), "dev", 4400);
    let root = config.root.clone();
    let engine = Engine::new(config, vec![Arc::new(NotesModule(root))], Fonts::new())?;
    canvas_engine::run(engine).await
}
