use axum::body::Body;
use axum::http::{Request, StatusCode};
use remote_pc_mcp_rs::audit::AuditLog;
use remote_pc_mcp_rs::config::{hash_token_hex, Config};
use remote_pc_mcp_rs::server::build_app;
use serde_json::{json, Value};
use std::path::PathBuf;
use tower::ServiceExt;

fn temp_dir(tag: &str) -> PathBuf {
    static COUNTER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "remote-pc-mcp-rs-test-{}-{}-{}",
        std::process::id(),
        tag,
        n
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

struct Fixture {
    app: axum::Router,
    jail: PathBuf,
    audit_path: PathBuf,
}

fn fixture() -> Fixture {
    let jail = temp_dir("jail");
    std::fs::write(jail.join("hello.txt"), "hello jail").unwrap();
    let audit_path = jail.join("audit.log");
    let toml = format!(
        r#"
bind = "127.0.0.1"
port = 0
audit_log = {audit:?}

[[clients]]
name = "juno"
token_sha256 = "{juno}"
profile = "standard"
allowed_folders = [{jail:?}]

[[clients]]
name = "reader"
token_sha256 = "{reader}"
profile = "restricted"
allowed_folders = [{jail:?}]

[[clients]]
name = "boss"
token_sha256 = "{boss}"
profile = "full"
"#,
        audit = audit_path.display().to_string(),
        jail = jail.display().to_string(),
        juno = hash_token_hex("juno-token"),
        reader = hash_token_hex("reader-token"),
        boss = hash_token_hex("boss-token"),
    );
    let mut config: Config = toml::from_str(&toml).unwrap();
    config.prepare().unwrap();
    let audit = AuditLog::open(config.audit_log.as_ref()).unwrap();
    Fixture {
        app: build_app(config, audit),
        jail,
        audit_path,
    }
}

async fn call(app: &axum::Router, token: Option<&str>, body: Value) -> (StatusCode, Value) {
    let mut req = Request::builder()
        .method("POST")
        .uri("/mcp")
        .header("content-type", "application/json");
    if let Some(token) = token {
        req = req.header("authorization", format!("Bearer {token}"));
    }
    let response = app
        .clone()
        .oneshot(req.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let value = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    (status, value)
}

fn rpc(method: &str, params: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params})
}

fn tool_call(name: &str, arguments: Value) -> Value {
    rpc("tools/call", json!({"name": name, "arguments": arguments}))
}

#[tokio::test]
async fn health_ok() {
    let f = fixture();
    let response = f
        .app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/health")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let value: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(value["status"], "ok");
    assert_eq!(value["name"], "remote-pc-mcp-rs");
}

#[tokio::test]
async fn auth_rejects_missing_and_wrong_accepts_right() {
    let f = fixture();
    let init = rpc("initialize", json!({"protocolVersion": "2025-03-26"}));
    let (status, _) = call(&f.app, None, init.clone()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = call(&f.app, Some("wrong-token"), init.clone()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, value) = call(&f.app, Some("juno-token"), init).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(value["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(value["result"]["serverInfo"]["name"], "remote-pc-mcp-rs");
}

#[tokio::test]
async fn notification_gets_202() {
    let f = fixture();
    let (status, value) = call(
        &f.app,
        Some("juno-token"),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(value, Value::Null);
}

#[tokio::test]
async fn tools_list_filtered_per_client() {
    let f = fixture();
    let (_, value) = call(&f.app, Some("reader-token"), rpc("tools/list", json!({}))).await;
    let names: Vec<&str> = value["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["read_file", "list_directory", "system_info"]);

    let (_, value) = call(&f.app, Some("boss-token"), rpc("tools/list", json!({}))).await;
    assert_eq!(value["result"]["tools"].as_array().unwrap().len(), 15);
}

#[tokio::test]
async fn allowlist_denial_is_rpc_error_naming_rule() {
    let f = fixture();
    let (_, value) = call(
        &f.app,
        Some("reader-token"),
        tool_call("shell_exec", json!({"command": "echo hi"})),
    )
    .await;
    assert_eq!(value["error"]["code"], -32001);
    assert!(value["error"]["message"]
        .as_str()
        .unwrap()
        .contains("tool allowlist"));
}

#[tokio::test]
async fn unknown_method_and_tool_errors() {
    let f = fixture();
    let (_, value) = call(&f.app, Some("juno-token"), rpc("nope/nope", json!({}))).await;
    assert_eq!(value["error"]["code"], -32601);
    let (_, value) = call(
        &f.app,
        Some("juno-token"),
        tool_call("nope_tool", json!({})),
    )
    .await;
    assert_eq!(value["error"]["code"], -32602);
}

#[tokio::test]
async fn jail_allows_inside_denies_escapes() {
    let f = fixture();
    // Inside: ok.
    let inside = f.jail.join("hello.txt");
    let (_, value) = call(
        &f.app,
        Some("reader-token"),
        tool_call("read_file", json!({"path": inside.display().to_string()})),
    )
    .await;
    let text = value["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("hello jail"), "got {text}");

    // ../ escape.
    let escape = f.jail.join("../secret.txt");
    let (_, value) = call(
        &f.app,
        Some("reader-token"),
        tool_call("read_file", json!({"path": escape.display().to_string()})),
    )
    .await;
    assert_eq!(value["error"]["code"], -32002);
    assert!(value["error"]["message"]
        .as_str()
        .unwrap()
        .contains("folder jail"));

    // Absolute path outside jail.
    let (_, value) = call(
        &f.app,
        Some("reader-token"),
        tool_call("read_file", json!({"path": "/etc/hostname"})),
    )
    .await;
    assert_eq!(value["error"]["code"], -32002);

    // Write outside denied, write inside ok.
    let outside = f.jail.parent().unwrap().join("evil.txt");
    let (_, value) = call(
        &f.app,
        Some("juno-token"),
        tool_call(
            "write_file",
            json!({"path": outside.display().to_string(), "content": "x"}),
        ),
    )
    .await;
    assert_eq!(value["error"]["code"], -32002);
    assert!(!outside.exists());
}

#[cfg(unix)]
#[tokio::test]
async fn jail_denies_symlink_escape() {
    let f = fixture();
    let link = f.jail.join("link-out");
    std::os::unix::fs::symlink("/etc", &link).unwrap();
    let target = link.join("hostname");
    let (_, value) = call(
        &f.app,
        Some("reader-token"),
        tool_call("read_file", json!({"path": target.display().to_string()})),
    )
    .await;
    assert_eq!(value["error"]["code"], -32002);
}

#[tokio::test]
async fn shell_exec_runs_and_reports() {
    let f = fixture();
    let (_, value) = call(
        &f.app,
        Some("juno-token"),
        tool_call("shell_exec", json!({"command": "echo from-shell"})),
    )
    .await;
    let text = value["result"]["content"][0]["text"].as_str().unwrap();
    let payload: Value = serde_json::from_str(text).unwrap();
    assert!(payload["stdout"].as_str().unwrap().contains("from-shell"));
    assert_eq!(payload["exit_code"], 0);
    assert_eq!(payload["timed_out"], false);
}

#[tokio::test]
async fn shell_working_dir_outside_jail_denied() {
    let f = fixture();
    let (_, value) = call(
        &f.app,
        Some("juno-token"),
        tool_call(
            "shell_exec",
            json!({"command": "echo hi", "working_dir": "/etc"}),
        ),
    )
    .await;
    assert_eq!(value["error"]["code"], -32002);
}

#[tokio::test]
async fn simple_mode_single_token_full_access() {
    let dir = temp_dir("simple");
    let toml = "single_token = \"simple-secret\"\n";
    let mut config: Config = toml::from_str(toml).unwrap();
    config.prepare().unwrap();
    let app = build_app(config, AuditLog::open(None).unwrap());
    let (_, value) = call(&app, Some("simple-secret"), rpc("tools/list", json!({}))).await;
    assert_eq!(value["result"]["tools"].as_array().unwrap().len(), 15);
    // No jail: read outside any folder works.
    let file = dir.join("anywhere.txt");
    std::fs::write(&file, "free").unwrap();
    let (_, value) = call(
        &app,
        Some("simple-secret"),
        tool_call("read_file", json!({"path": file.display().to_string()})),
    )
    .await;
    assert!(value["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("free"));
}

#[tokio::test]
async fn audit_log_records_without_token() {
    let f = fixture();
    let _ = call(
        &f.app,
        Some("juno-token"),
        tool_call("system_info", json!({})),
    )
    .await;
    let _ = call(
        &f.app,
        Some("reader-token"),
        tool_call("shell_exec", json!({"command": "echo hi"})),
    )
    .await;
    let log = std::fs::read_to_string(&f.audit_path).unwrap();
    let entries: Vec<Value> = log
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0]["client"], "juno");
    assert_eq!(entries[0]["outcome"], "ok");
    assert_eq!(entries[1]["outcome"], "denied");
    assert!(!log.contains("juno-token"));
    assert!(!log.contains("reader-token"));
}

#[test]
fn base64_and_timestamp() {
    use remote_pc_mcp_rs::audit::format_rfc3339;
    use remote_pc_mcp_rs::input::base64_encode;
    assert_eq!(base64_encode(b""), "");
    assert_eq!(base64_encode(b"f"), "Zg==");
    assert_eq!(base64_encode(b"fo"), "Zm8=");
    assert_eq!(base64_encode(b"foo"), "Zm9v");
    assert_eq!(base64_encode(b"hello world"), "aGVsbG8gd29ybGQ=");
    assert_eq!(format_rfc3339(0), "1970-01-01T00:00:00Z");
    assert_eq!(format_rfc3339(1_766_000_000), "2025-12-17T19:33:20Z");
}
