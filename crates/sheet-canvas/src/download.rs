//! Exports that the person asks for on the page.

use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use canvas_engine::axum::http::{StatusCode, header};
use canvas_engine::axum::response::{IntoResponse, Response};
use canvas_engine::serde_json::Value;
use canvas_engine::tools::arg_str;
use canvas_engine::{Engine, ToolError, doc_key};

use crate::{KIND, SheetModule, blocking, tools};

impl SheetModule {
    /// `POST /api/sheet/export`, with what the `export` tool takes. The first line of the answer is
    /// what the tool says, as JSON, and the rest is the file, for the browser to keep. `seen` is a
    /// snapshot of the page's document in base64, so that the file is what the person sees.
    pub(crate) async fn download(&self, engine: &Arc<Engine>, ask: &Value) -> Response {
        match self.made(engine, ask).await {
            Ok(body) => {
                // Only ever a download: a page in it would otherwise run beside the canvas.
                let headers = [
                    (header::CONTENT_TYPE, "application/octet-stream"),
                    (header::CONTENT_DISPOSITION, "attachment"),
                    (header::CACHE_CONTROL, "no-store"),
                    (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
                ];
                (headers, body).into_response()
            }
            Err(why) => (StatusCode::UNPROCESSABLE_ENTITY, why.0).into_response(),
        }
    }

    async fn made(&self, engine: &Arc<Engine>, ask: &Value) -> Result<Vec<u8>, ToolError> {
        if let Some(seen) = ask["seen"].as_str() {
            let seen = STANDARD.decode(seen).unwrap_or_default();
            let key = doc_key(KIND, &tools::book_path(arg_str(ask, "path")?)?);
            engine.docs.open(&key).await?.arrive(&seen).await?;
        }
        let said = self.export(engine, ask).await?.structured.unwrap_or_default();
        let file = self.root.join(said["file"].as_str().unwrap_or_default());
        let bytes = blocking(move || std::fs::read(file)).await?;
        let bytes = bytes.map_err(|why| {
            ToolError::new(format!("The file was written but could not be read: {why}"))
        })?;
        let mut body = format!("{said}\n").into_bytes();
        body.extend(bytes);
        Ok(body)
    }
}
