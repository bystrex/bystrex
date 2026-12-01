//! Bystrex MCP server: an AI agent gets the site schema, project checks,
//! the event list and page rendering. Transport is stdio, JSON-RPC 2.0,
//! one message per line. v1 tools are read-only: the agent makes changes
//! by editing project files.
//!
//! The tools never return customers' personal data.

use std::path::{Path, PathBuf};

use bystrex_core::Project;
use bystrex_db::Db;
use bystrex_web::AppState;
use serde_json::{json, Value};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};

mod tools;

/// MCP protocol versions the server understands; the first one is preferred.
const PROTOCOLS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

#[derive(Debug, thiserror::Error)]
pub enum McpError {
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Db(#[from] bystrex_db::DbError),
    #[error(transparent)]
    Web(#[from] bystrex_web::WebError),
}

/// Server for one site.
pub struct Server {
    root: PathBuf,
    state: AppState,
}

impl Server {
    /// Opens the site in `root`: its database and project.
    pub async fn open(root: &Path) -> Result<Self, McpError> {
        let (project, _) = Project::load_lenient(root);
        let db = Db::open(&project.db_path()).await?;
        Self::new(root, db).await
    }

    pub async fn new(root: &Path, db: Db) -> Result<Self, McpError> {
        let state = AppState::for_tools(root, db).await?;
        Ok(Self {
            root: root.to_path_buf(),
            state,
        })
    }

    /// Handles messages from `input` and writes replies to `output` until end of input.
    pub async fn run<R, W>(&self, input: R, mut output: W) -> Result<(), McpError>
    where
        R: AsyncBufRead + Unpin,
        W: AsyncWrite + Unpin,
    {
        let mut lines = input.lines();
        while let Some(line) = lines.next_line().await? {
            if line.trim().is_empty() {
                continue;
            }
            let reply = match serde_json::from_str::<Value>(&line) {
                Ok(message) => self.handle(message).await,
                Err(e) => Some(error(Value::Null, -32700, &format!("not JSON: {e}"))),
            };
            if let Some(reply) = reply {
                output.write_all(reply.to_string().as_bytes()).await?;
                output.write_all(b"\n").await?;
                output.flush().await?;
            }
        }
        Ok(())
    }

    /// Reply to one message; notifications get no reply.
    pub async fn handle(&self, message: Value) -> Option<Value> {
        if let Value::Array(batch) = message {
            let mut out = Vec::new();
            for item in batch {
                out.extend(Box::pin(self.handle(item)).await);
            }
            return (!out.is_empty()).then_some(Value::Array(out));
        }
        let id = message.get("id").cloned();
        let method = message["method"].as_str().unwrap_or_default();
        let params = message.get("params").cloned().unwrap_or(Value::Null);
        let id = id?;
        let result = match method {
            "initialize" => Ok(initialize(&params)),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": tools::list() })),
            "tools/call" => self.call(&params).await,
            "" => Err((-32600, "no method field".to_owned())),
            other => Err((-32601, format!("method {other} is not supported"))),
        };
        Some(match result {
            Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
            Err((code, text)) => error(id, code, &text),
        })
    }

    async fn call(&self, params: &Value) -> Result<Value, (i64, String)> {
        let name = params["name"]
            .as_str()
            .ok_or((-32602, "no tool name".to_owned()))?;
        let args = params.get("arguments").cloned().unwrap_or(json!({}));
        let outcome = tools::call(&self.root, &self.state, name, &args)
            .await
            .ok_or_else(|| (-32602, format!("no tool {name}")))?;
        Ok(match outcome {
            Ok(value) => json!({
                "content": [{"type": "text", "text": pretty(&value)}],
                "structuredContent": value,
                "isError": false,
            }),
            Err(text) => json!({
                "content": [{"type": "text", "text": text}],
                "isError": true,
            }),
        })
    }
}

fn initialize(params: &Value) -> Value {
    let asked = params["protocolVersion"].as_str().unwrap_or_default();
    let version = PROTOCOLS
        .iter()
        .find(|v| **v == asked)
        .unwrap_or(&PROTOCOLS[0]);
    json!({
        "protocolVersion": version,
        "capabilities": { "tools": {} },
        "serverInfo": { "name": "bystrex", "version": env!("CARGO_PKG_VERSION") },
        "instructions": "A Bystrex site. Start with get_schema; after editing files \
                         call check, and view pages with render_page.",
    })
}

fn error(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

fn pretty(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string())
}
