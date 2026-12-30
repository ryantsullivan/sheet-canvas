//! MCP over stdio: newline-delimited JSON-RPC 2.0. It has tools, and as resources the pages for the
//! inside of a conversation.

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;
use tokio::task::AbortHandle;

use crate::{Engine, views};

/// Protocol versions this server speaks, newest first.
pub const PROTOCOL_VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

/// Serve MCP on this process's stdin and stdout until stdin closes.
pub async fn serve_stdio(engine: Arc<Engine>) -> anyhow::Result<()> {
    serve(engine, tokio::io::stdin(), tokio::io::stdout()).await
}

/// Serve MCP on any reader and writer (the tests use in-memory pipes).
pub async fn serve<R, W>(engine: Arc<Engine>, reader: R, mut writer: W) -> anyhow::Result<()>
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let (tx, mut rx) = mpsc::unbounded_channel::<Value>();
    let writer_task = tokio::spawn(async move {
        while let Some(message) = rx.recv().await {
            let mut line = serde_json::to_vec(&message).unwrap_or_default();
            line.push(b'\n');
            if writer.write_all(&line).await.is_err() || writer.flush().await.is_err() {
                break;
            }
        }
    });

    let mut lines = BufReader::new(reader).lines();
    let mut calls = tokio::task::JoinSet::new();
    // The calls that end when they are cancelled, by the id of their request.
    let running: Arc<Mutex<HashMap<String, AbortHandle>>> = Arc::default();
    while let Some(line) = lines.next_line().await? {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let message: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(_) => {
                let _ = tx.send(error(Value::Null, -32700, "The message is not valid JSON."));
                continue;
            }
        };
        // A batch is an array of messages.
        let batch = match message {
            Value::Array(items) => items,
            other => vec![other],
        };
        for message in batch {
            if message["method"] == "notifications/cancelled" {
                let id = message["params"]["requestId"].to_string();
                if let Some(call) = running.lock().unwrap().remove(&id) {
                    call.abort();
                }
                continue;
            }
            // A call that writes is never stopped halfway.
            let id = only_reads(&engine, &message).then(|| message["id"].to_string());
            let (engine, tx) = (engine.clone(), tx.clone());
            // Held until the call is listed, so that it cannot end before that.
            let mut listed = running.lock().unwrap();
            let (running, ended) = (running.clone(), id.clone());
            let call = calls.spawn(async move {
                let reply = handle(&engine, message).await;
                if let Some(id) = ended {
                    running.lock().unwrap().remove(&id);
                }
                if let Some(reply) = reply {
                    let _ = tx.send(reply);
                }
            });
            if let Some(id) = id {
                listed.insert(id, call);
            }
        }
    }
    while calls.join_next().await.is_some() {}
    drop(tx);
    let _ = writer_task.await;
    Ok(())
}

/// Whether a message calls a tool that changes nothing.
fn only_reads(engine: &Engine, message: &Value) -> bool {
    let name = message["params"]["name"].as_str().unwrap_or_default();
    message["method"] == "tools/call"
        && message.get("id").is_some()
        && engine.modules.iter().flat_map(|m| m.tools()).any(|t| t.name == name && t.read_only)
}

/// Answer one message. Notifications (no `id`) get no answer.
pub async fn handle(engine: &Arc<Engine>, message: Value) -> Option<Value> {
    let id = message.get("id").cloned();
    let method = message.get("method").and_then(Value::as_str).unwrap_or_default();
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    let id = match id {
        Some(id) => id,
        None => return None,
    };
    let result = match method {
        "initialize" => Ok(initialize(engine, &params)),
        "ping" => Ok(json!({})),
        "tools/list" => {
            let views = engine.shows_views().then(|| views::addresses(engine));
            let tools = engine.modules.iter().flat_map(|m| m.tools());
            let tools: Vec<Value> = tools.filter_map(|t| t.listed(views.as_ref())).collect();
            Ok(json!({ "tools": tools }))
        }
        "tools/call" => Ok(call_tool(engine, &params).await),
        "resources/list" if engine.shows_views() => Ok(views::list(engine)),
        "resources/list" => Ok(json!({ "resources": [] })),
        "resources/templates/list" => Ok(json!({ "resourceTemplates": [] })),
        "resources/read" => views::read_resource(engine, &params),
        "prompts/list" => Ok(json!({ "prompts": [] })),
        "" => Err((-32600, "The message has no method.".to_string())),
        other => Err((-32601, format!("Unknown method `{other}`."))),
    };
    Some(match result {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err((code, message)) => error(id, code, &message),
    })
}

fn initialize(engine: &Engine, params: &Value) -> Value {
    let asked = params.get("protocolVersion").and_then(Value::as_str).unwrap_or_default();
    let version = PROTOCOL_VERSIONS.iter().find(|v| **v == asked).unwrap_or(&PROTOCOL_VERSIONS[0]);
    let shows = views::shown_by(params) && engine.modules.iter().any(|m| !m.views().is_empty());
    engine.shows_views.store(shows, Ordering::Relaxed);
    let mut result = json!({
        "protocolVersion": version,
        "capabilities": { "tools": { "listChanged": false } },
        "serverInfo": { "name": engine.config.name, "version": engine.config.version },
    });
    if shows {
        result["capabilities"]["resources"] = json!({ "listChanged": false });
        result["capabilities"]["extensions"] = json!({ views::EXTENSION: {} });
    }
    if !engine.config.instructions.is_empty() {
        result["instructions"] = json!(engine.config.instructions);
    }
    result
}

async fn call_tool(engine: &Arc<Engine>, params: &Value) -> Value {
    let name = params.get("name").and_then(Value::as_str).unwrap_or_default();
    let args = match params.get("arguments") {
        Some(Value::Object(map)) => Value::Object(map.clone()),
        _ => json!({}),
    };
    let Some(module) =
        engine.modules.iter().find(|m| m.tools().iter().any(|t| t.name == name)).cloned()
    else {
        return crate::ToolOutput::text(format!("There is no tool named `{name}`.")).to_json(true);
    };
    match module.call(engine, name, args).await {
        Ok(output) => output.to_json(false),
        Err(err) => crate::ToolOutput::text(err.0).to_json(true),
    }
}

fn error(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}
