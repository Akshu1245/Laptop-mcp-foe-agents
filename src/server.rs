use crate::audit::AuditLog;
use crate::config::Config;
use crate::tools::{self, ProcessRegistry, ToolError, ToolOutput};
use axum::{
    body::Bytes,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde_json::{json, Value};
use std::sync::{Arc, RwLock};
use std::time::Instant;

pub struct AppState {
    pub config: Arc<RwLock<Config>>,
    pub registry: ProcessRegistry,
    pub audit: AuditLog,
}

pub fn build_app(config: Config, audit: AuditLog) -> Router {
    build_app_shared(Arc::new(RwLock::new(config)), audit)
}

pub fn build_app_shared(config: Arc<RwLock<Config>>, audit: AuditLog) -> Router {
    let state = Arc::new(AppState {
        config,
        registry: ProcessRegistry::default(),
        audit,
    });
    Router::new()
        .route("/health", get(health))
        .route(
            "/mcp",
            post(mcp).get(method_not_allowed).delete(method_not_allowed),
        )
        .with_state(state)
}

async fn health() -> Json<Value> {
    Json(json!({
        "status": "ok",
        "name": "remote-pc-mcp-rs",
        "version": env!("CARGO_PKG_VERSION"),
    }))
}

async fn method_not_allowed() -> StatusCode {
    StatusCode::METHOD_NOT_ALLOWED
}

async fn mcp(State(state): State<Arc<AppState>>, headers: HeaderMap, body: Bytes) -> Response {
    let token = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "));
    let client = token.and_then(|t| {
        state
            .config
            .read()
            .ok()
            .and_then(|cfg| cfg.authenticate(t).cloned())
    });
    let Some(client) = client else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({"error": "missing or invalid bearer token"})),
        )
            .into_response();
    };

    let parsed: Result<Value, _> = serde_json::from_slice(&body);
    let Ok(message) = parsed else {
        return rpc_error_response(Value::Null, -32700, "parse error: body is not JSON");
    };

    // Batch arrays are accepted for compatibility; each entry is handled
    // independently and notifications drop out of the response array.
    if let Some(batch) = message.as_array() {
        let mut replies = Vec::new();
        for entry in batch {
            if let Some(reply) = handle_one(&state, &client, entry).await {
                replies.push(reply);
            }
        }
        if replies.is_empty() {
            return StatusCode::ACCEPTED.into_response();
        }
        return Json(Value::Array(replies)).into_response();
    }

    match handle_one(&state, &client, &message).await {
        Some(reply) => Json(reply).into_response(),
        None => StatusCode::ACCEPTED.into_response(),
    }
}

fn rpc_error_response(id: Value, code: i64, message: &str) -> Response {
    Json(json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {"code": code, "message": message},
    }))
    .into_response()
}

fn rpc_error(id: Value, code: i64, message: String) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

fn rpc_result(id: Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

/// Returns None for notifications (no response body, HTTP 202).
async fn handle_one(
    state: &AppState,
    client: &crate::config::Client,
    message: &Value,
) -> Option<Value> {
    let id = message.get("id").cloned();
    let method = message.get("method").and_then(Value::as_str).unwrap_or("");
    let params = message.get("params").cloned().unwrap_or_else(|| json!({}));

    if id.is_none() {
        // Notification. notifications/initialized and friends: accept silently.
        // A tools/call sent without an id still runs, audited, no reply.
        if method == "tools/call" {
            let _ = run_tool(state, client, &params).await;
        }
        return None;
    }
    let id = id.expect("checked above");

    match method {
        "initialize" => {
            let requested = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or("2025-03-26");
            Some(rpc_result(
                id,
                json!({
                    "protocolVersion": requested,
                    "capabilities": {"tools": {}},
                    "serverInfo": {
                        "name": "remote-pc-mcp-rs",
                        "version": env!("CARGO_PKG_VERSION"),
                    },
                }),
            ))
        }
        "ping" => Some(rpc_result(id, json!({}))),
        "tools/list" => {
            let tools: Vec<Value> = tools::tool_definitions()
                .into_iter()
                .filter(|t| {
                    t["name"]
                        .as_str()
                        .map(|n| client.may_use(n))
                        .unwrap_or(false)
                })
                .collect();
            Some(rpc_result(id, json!({"tools": tools})))
        }
        "tools/call" => Some(match run_tool(state, client, &params).await {
            Ok(content) => rpc_result(id, json!({"content": content, "isError": false})),
            Err((code, message, is_tool_error)) => {
                if is_tool_error {
                    rpc_result(
                        id,
                        json!({
                            "content": [{"type": "text", "text": message}],
                            "isError": true,
                        }),
                    )
                } else {
                    rpc_error(id, code, message)
                }
            }
        }),
        _ => Some(rpc_error(id, -32601, format!("method not found: {method}"))),
    }
}

/// Ok(content blocks) or Err((rpc code, message, is_tool_error)).
/// Denials and unknown tools are JSON-RPC errors; execution failures are
/// tool results with isError=true.
async fn run_tool(
    state: &AppState,
    client: &crate::config::Client,
    params: &Value,
) -> Result<Vec<Value>, (i64, String, bool)> {
    let started = Instant::now();
    let name = params.get("name").and_then(Value::as_str).unwrap_or("");
    let args = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let command = args.get("command").and_then(Value::as_str);

    let outcome = if !tools::is_known_tool(name) {
        Err((-32602, format!("unknown tool: {name}"), false))
    } else if !client.may_use(name) {
        Err((
            -32001,
            format!(
                "tool allowlist: client '{}' is not allowed to use '{name}'",
                client.name
            ),
            false,
        ))
    } else {
        match tools::call_tool(&state.registry, client, name, &args).await {
            Ok(ToolOutput::Json(value)) => Ok(vec![json!({
                "type": "text",
                "text": value.to_string(),
            })]),
            Ok(ToolOutput::Content(blocks)) => Ok(blocks),
            Err(ToolError::Denied(msg)) => Err((-32002, msg, false)),
            Err(ToolError::Failed(msg)) => Err((0, msg, true)),
        }
    };

    let label = match &outcome {
        Ok(_) => "ok",
        Err((_, _, true)) => "error",
        Err(_) => "denied",
    };
    let duration_ms = started.elapsed().as_millis();
    state
        .audit
        .record(&client.name, name, label, duration_ms, command);
    eprintln!(
        "[{}] {} {} {} {}ms",
        crate::audit::format_rfc3339(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0)
        ),
        client.name,
        name,
        label,
        duration_ms
    );
    outcome
}
