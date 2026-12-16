use crate::config::Client;
use crate::jail::jail_resolve;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use tokio::io::AsyncReadExt;
use tokio::process::{Child, Command};

pub const MAX_READ_BYTES: u64 = 2 * 1024 * 1024;
pub const MAX_DOWNLOAD_BYTES: u64 = 50 * 1024 * 1024;
const MAX_OUTPUT_BYTES: usize = 1024 * 1024;

/// Why a tool call failed. Denials become JSON-RPC errors naming the rule;
/// plain errors become MCP tool results with isError=true.
pub enum ToolError {
    Denied(String),
    Failed(String),
}

pub type ToolResult = Result<Value, ToolError>;

fn failed<T>(msg: impl Into<String>) -> Result<T, ToolError> {
    Err(ToolError::Failed(msg.into()))
}

pub fn tool_definitions() -> Vec<Value> {
    vec![
        def("shell_exec", "Run a shell command (PowerShell on Windows, sh on Linux) and wait for it to finish.",
            json!({"type":"object","properties":{
                "command":{"type":"string"},
                "working_dir":{"type":"string"},
                "timeout":{"type":"integer","description":"Seconds, default 30, max 600"}},
                "required":["command"]})),
        def("start_process", "Start a background shell command. Returns its pid.",
            json!({"type":"object","properties":{
                "command":{"type":"string"},
                "working_dir":{"type":"string"}},
                "required":["command"]})),
        def("get_process_output", "Get status and captured stdout/stderr tail of a background process.",
            json!({"type":"object","properties":{
                "pid":{"type":"integer"},
                "tail_lines":{"type":"integer"}},
                "required":["pid"]})),
        def("kill_process", "Kill a background process and its process tree.",
            json!({"type":"object","properties":{
                "pid":{"type":"integer"}},
                "required":["pid"]})),
        def("read_file", "Read a UTF-8 text file (max 2 MB) inside the client's allowed folders.",
            json!({"type":"object","properties":{"path":{"type":"string"}},"required":["path"]})),
        def("write_file", "Write a UTF-8 text file inside the client's allowed folders. Creates parent directories inside the jail.",
            json!({"type":"object","properties":{
                "path":{"type":"string"},"content":{"type":"string"}},
                "required":["path","content"]})),
        def("list_directory", "List a directory inside the client's allowed folders.",
            json!({"type":"object","properties":{"path":{"type":"string"}},"required":["path"]})),
        def("system_info", "Hostname, OS, CPU cores, RAM, uptime.",
            json!({"type":"object","properties":{}})),
        def("download_file", "Download a URL to a file inside the client's allowed folders (max 50 MB). No auth headers are forwarded.",
            json!({"type":"object","properties":{
                "url":{"type":"string"},"path":{"type":"string"}},
                "required":["url","path"]})),
        def("take_screenshot", "Take a screenshot of the primary display. Returns a PNG image.",
            json!({"type":"object","properties":{}})),
        def("click", "Click the mouse at x, y. Button: left (default), right, middle.",
            json!({"type":"object","properties":{
                "x":{"type":"integer"},"y":{"type":"integer"},
                "button":{"type":"string","enum":["left","right","middle"]}},
                "required":["x","y"]})),
        def("move_mouse", "Move the mouse cursor to x, y.",
            json!({"type":"object","properties":{
                "x":{"type":"integer"},"y":{"type":"integer"}},
                "required":["x","y"]})),
        def("type_text", "Type text with the keyboard.",
            json!({"type":"object","properties":{"text":{"type":"string"}},"required":["text"]})),
        def("press_key", "Press a key or combo, e.g. enter, esc, f5, ctrl+c, alt+tab, win+r.",
            json!({"type":"object","properties":{"key":{"type":"string"}},"required":["key"]})),
        def("scroll", "Scroll at x, y. delta: positive scrolls down, negative up. Or direction up/down with amount.",
            json!({"type":"object","properties":{
                "x":{"type":"integer"},"y":{"type":"integer"},
                "delta":{"type":"integer"},
                "direction":{"type":"string","enum":["up","down"]},
                "amount":{"type":"integer"}},
                "required":["x","y"]})),
    ]
}

fn def(name: &str, description: &str, input_schema: Value) -> Value {
    json!({"name": name, "description": description, "inputSchema": input_schema})
}

pub fn is_known_tool(name: &str) -> bool {
    tool_definitions()
        .iter()
        .any(|t| t["name"].as_str() == Some(name))
}

struct ProcEntry {
    owner: String,
    child: Child,
    stdout: Arc<Mutex<String>>,
    stderr: Arc<Mutex<String>>,
}

#[derive(Default)]
pub struct ProcessRegistry {
    procs: Mutex<HashMap<u32, ProcEntry>>,
}

pub enum ToolOutput {
    Json(Value),
    /// Raw MCP content blocks (screenshot image + text).
    Content(Vec<Value>),
}

pub async fn call_tool(
    registry: &ProcessRegistry,
    client: &Client,
    name: &str,
    args: &Value,
) -> Result<ToolOutput, ToolError> {
    match name {
        "take_screenshot" | "click" | "move_mouse" | "type_text" | "press_key" | "scroll" => {
            crate::input::call(name, args).await
        }
        _ => call_core(registry, client, name, args)
            .await
            .map(ToolOutput::Json),
    }
}

async fn call_core(
    registry: &ProcessRegistry,
    client: &Client,
    name: &str,
    args: &Value,
) -> ToolResult {
    match name {
        "shell_exec" => shell_exec(client, args).await,
        "start_process" => start_process(registry, client, args).await,
        "get_process_output" => get_process_output(registry, client, args),
        "kill_process" => kill_process(registry, client, args).await,
        "read_file" => read_file(client, args),
        "write_file" => write_file(client, args),
        "list_directory" => list_directory(client, args),
        "system_info" => Ok(system_info()),
        "download_file" => download_file(client, args).await,
        _ => failed(format!("unknown tool '{name}'")),
    }
}

fn arg_str<'a>(args: &'a Value, key: &str) -> Result<&'a str, ToolError> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| ToolError::Failed(format!("missing string argument '{key}'")))
}

fn working_dir(client: &Client, args: &Value) -> Result<PathBuf, ToolError> {
    match args.get("working_dir").and_then(Value::as_str) {
        Some(dir) => jail_resolve(client, Path::new(dir)).map_err(ToolError::Denied),
        None => match client.jail_roots.first() {
            Some(root) => Ok(root.clone()),
            None if client.no_jail => Ok(std::env::var_os("USERPROFILE")
                .or_else(|| std::env::var_os("HOME"))
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("."))),
            None => Err(ToolError::Denied(format!(
                "folder jail: client '{}' has no allowed_folders to run in",
                client.name
            ))),
        },
    }
}

fn shell_command(command: &str) -> Command {
    #[cfg(windows)]
    let mut cmd = {
        let mut c = Command::new("powershell");
        c.args(["-NoProfile", "-Command", command]);
        c
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let mut c = Command::new("sh");
        c.args(["-c", command]);
        c
    };
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    cmd.process_group(0);
    cmd
}

async fn read_capped<R: tokio::io::AsyncRead + Unpin>(mut reader: R) -> String {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match reader.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if buf.len() < MAX_OUTPUT_BYTES {
                    let take = n.min(MAX_OUTPUT_BYTES - buf.len());
                    buf.extend_from_slice(&chunk[..take]);
                }
            }
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

async fn shell_exec(client: &Client, args: &Value) -> ToolResult {
    let command = arg_str(args, "command")?;
    let dir = working_dir(client, args)?;
    let timeout = args
        .get("timeout")
        .and_then(Value::as_u64)
        .unwrap_or(30)
        .clamp(1, 600);
    let mut child = shell_command(command)
        .current_dir(&dir)
        .spawn()
        .map_err(|e| ToolError::Failed(format!("spawn failed: {e}")))?;
    let out_task = tokio::spawn(read_capped(child.stdout.take().expect("piped stdout")));
    let err_task = tokio::spawn(read_capped(child.stderr.take().expect("piped stderr")));
    let wait = tokio::time::timeout(std::time::Duration::from_secs(timeout), child.wait()).await;
    let (exit_code, timed_out) = match wait {
        Ok(Ok(status)) => (status.code(), false),
        Ok(Err(e)) => return failed(format!("wait failed: {e}")),
        Err(_) => {
            kill_tree(child.id());
            let _ = child.kill().await;
            let _ = child.wait().await;
            (None, true)
        }
    };
    let stdout = out_task.await.unwrap_or_default();
    let stderr = err_task.await.unwrap_or_default();
    Ok(json!({
        "stdout": stdout,
        "stderr": stderr,
        "exit_code": exit_code,
        "timed_out": timed_out,
    }))
}

async fn start_process(registry: &ProcessRegistry, client: &Client, args: &Value) -> ToolResult {
    let command = arg_str(args, "command")?;
    let dir = working_dir(client, args)?;
    let mut child = shell_command(command)
        .current_dir(&dir)
        .spawn()
        .map_err(|e| ToolError::Failed(format!("spawn failed: {e}")))?;
    let pid = child
        .id()
        .ok_or_else(|| ToolError::Failed("no pid".into()))?;
    let stdout = Arc::new(Mutex::new(String::new()));
    let stderr = Arc::new(Mutex::new(String::new()));
    spawn_collector(child.stdout.take().expect("piped stdout"), stdout.clone());
    spawn_collector(child.stderr.take().expect("piped stderr"), stderr.clone());
    registry.procs.lock().expect("registry lock").insert(
        pid,
        ProcEntry {
            owner: client.name.clone(),
            child,
            stdout,
            stderr,
        },
    );
    Ok(json!({"pid": pid}))
}

fn spawn_collector<R: tokio::io::AsyncRead + Unpin + Send + 'static>(
    mut reader: R,
    buf: Arc<Mutex<String>>,
) {
    tokio::spawn(async move {
        let mut chunk = [0u8; 8192];
        loop {
            match reader.read(&mut chunk).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if let Ok(mut guard) = buf.lock() {
                        if guard.len() < MAX_OUTPUT_BYTES {
                            guard.push_str(&String::from_utf8_lossy(&chunk[..n]));
                        }
                    }
                }
            }
        }
    });
}

fn owned_entry<'a>(
    procs: &'a mut HashMap<u32, ProcEntry>,
    client: &Client,
    pid: u32,
) -> Result<&'a mut ProcEntry, ToolError> {
    let entry = procs
        .get_mut(&pid)
        .ok_or_else(|| ToolError::Failed(format!("no tracked process with pid {pid}")))?;
    if entry.owner != client.name {
        return Err(ToolError::Denied(format!(
            "process ownership: pid {pid} belongs to another client"
        )));
    }
    Ok(entry)
}

fn tail(text: &str, lines: usize) -> String {
    let all: Vec<&str> = text.lines().collect();
    let start = all.len().saturating_sub(lines);
    all[start..].join("\n")
}

fn get_process_output(registry: &ProcessRegistry, client: &Client, args: &Value) -> ToolResult {
    let pid = args
        .get("pid")
        .and_then(Value::as_u64)
        .ok_or_else(|| ToolError::Failed("missing integer argument 'pid'".into()))?
        as u32;
    let tail_lines = args
        .get("tail_lines")
        .and_then(Value::as_u64)
        .unwrap_or(100) as usize;
    let mut procs = registry.procs.lock().expect("registry lock");
    let entry = owned_entry(&mut procs, client, pid)?;
    let (running, exit_code) = match entry.child.try_wait() {
        Ok(Some(status)) => (false, status.code()),
        Ok(None) => (true, None),
        Err(_) => (false, None),
    };
    let stdout = entry
        .stdout
        .lock()
        .map(|g| tail(&g, tail_lines))
        .unwrap_or_default();
    let stderr = entry
        .stderr
        .lock()
        .map(|g| tail(&g, tail_lines))
        .unwrap_or_default();
    Ok(json!({
        "pid": pid,
        "running": running,
        "exit_code": exit_code,
        "stdout": stdout,
        "stderr": stderr,
    }))
}

async fn kill_process(registry: &ProcessRegistry, client: &Client, args: &Value) -> ToolResult {
    let pid = args
        .get("pid")
        .and_then(Value::as_u64)
        .ok_or_else(|| ToolError::Failed("missing integer argument 'pid'".into()))?
        as u32;
    let mut entry = {
        let mut procs = registry.procs.lock().expect("registry lock");
        // Ownership check before removal.
        let owner = procs
            .get(&pid)
            .map(|e| e.owner.clone())
            .ok_or_else(|| ToolError::Failed(format!("no tracked process with pid {pid}")))?;
        if owner != client.name {
            return Err(ToolError::Denied(format!(
                "process ownership: pid {pid} belongs to another client"
            )));
        }
        procs.remove(&pid).expect("checked above")
    };
    kill_tree(Some(pid));
    let _ = entry.child.kill().await;
    let status = entry.child.wait().await.ok();
    Ok(json!({"pid": pid, "killed": true, "exit_code": status.and_then(|s| s.code())}))
}

/// Best-effort process-tree kill: taskkill /T on Windows, process-group
/// SIGTERM on Unix (children are spawned in their own group).
fn kill_tree(pid: Option<u32>) {
    let Some(pid) = pid else { return };
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(unix)]
    {
        let _ = std::process::Command::new("kill")
            .args(["-TERM", &format!("-{pid}")])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

fn read_file(client: &Client, args: &Value) -> ToolResult {
    let path =
        jail_resolve(client, Path::new(arg_str(args, "path")?)).map_err(ToolError::Denied)?;
    let meta = std::fs::metadata(&path)
        .map_err(|e| ToolError::Failed(format!("{}: {e}", path.display())))?;
    if !meta.is_file() {
        return failed(format!("{} is not a file", path.display()));
    }
    if meta.len() > MAX_READ_BYTES {
        return failed(format!(
            "file is {} bytes, over the {MAX_READ_BYTES} byte read cap",
            meta.len()
        ));
    }
    let bytes =
        std::fs::read(&path).map_err(|e| ToolError::Failed(format!("{}: {e}", path.display())))?;
    if bytes.contains(&0) {
        return failed("file looks binary (contains NUL bytes)");
    }
    let content = String::from_utf8(bytes)
        .map_err(|_| ToolError::Failed("file is not valid UTF-8 text".into()))?;
    Ok(json!({"path": path.display().to_string(), "content": content}))
}

fn write_file(client: &Client, args: &Value) -> ToolResult {
    let path =
        jail_resolve(client, Path::new(arg_str(args, "path")?)).map_err(ToolError::Denied)?;
    let content = arg_str(args, "content")?;
    if let Some(parent) = path.parent() {
        // Parent is inside the jail by construction of jail_resolve.
        std::fs::create_dir_all(parent)
            .map_err(|e| ToolError::Failed(format!("create {}: {e}", parent.display())))?;
    }
    std::fs::write(&path, content)
        .map_err(|e| ToolError::Failed(format!("{}: {e}", path.display())))?;
    Ok(json!({"path": path.display().to_string(), "bytes": content.len()}))
}

fn list_directory(client: &Client, args: &Value) -> ToolResult {
    let path =
        jail_resolve(client, Path::new(arg_str(args, "path")?)).map_err(ToolError::Denied)?;
    let entries = std::fs::read_dir(&path)
        .map_err(|e| ToolError::Failed(format!("{}: {e}", path.display())))?;
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let meta = entry.metadata().ok();
        out.push(json!({
            "name": entry.file_name().to_string_lossy(),
            "type": if meta.as_ref().map(|m| m.is_dir()).unwrap_or(false) { "dir" } else { "file" },
            "size": meta.map(|m| m.len()).unwrap_or(0),
        }));
    }
    out.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    Ok(json!({"path": path.display().to_string(), "entries": out}))
}

fn system_info() -> Value {
    let mut sys = sysinfo::System::new();
    sys.refresh_memory();
    sys.refresh_cpu_all();
    json!({
        "hostname": sysinfo::System::host_name(),
        "os": sysinfo::System::name(),
        "os_version": sysinfo::System::os_version(),
        "arch": sysinfo::System::cpu_arch(),
        "cpu_cores_physical": sys.physical_core_count(),
        "cpu_cores_logical": sys.cpus().len(),
        "ram_total_bytes": sys.total_memory(),
        "ram_used_bytes": sys.used_memory(),
        "uptime_seconds": sysinfo::System::uptime(),
    })
}

async fn download_file(client: &Client, args: &Value) -> ToolResult {
    let url = arg_str(args, "url")?.to_string();
    let path =
        jail_resolve(client, Path::new(arg_str(args, "path")?)).map_err(ToolError::Denied)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| ToolError::Failed(format!("create {}: {e}", parent.display())))?;
    }
    let dest = path.clone();
    let bytes = tokio::task::spawn_blocking(move || -> Result<u64, String> {
        let response = ureq::get(&url)
            .timeout(std::time::Duration::from_secs(120))
            .call()
            .map_err(|e| format!("download failed: {e}"))?;
        let mut reader = response.into_reader();
        let mut file =
            std::fs::File::create(&dest).map_err(|e| format!("create {}: {e}", dest.display()))?;
        let mut limited = std::io::Read::take(&mut reader, MAX_DOWNLOAD_BYTES + 1);
        let written = std::io::copy(&mut limited, &mut file)
            .map_err(|e| format!("write {}: {e}", dest.display()))?;
        if written > MAX_DOWNLOAD_BYTES {
            drop(file);
            let _ = std::fs::remove_file(&dest);
            return Err(format!(
                "download exceeded the {MAX_DOWNLOAD_BYTES} byte cap, file removed"
            ));
        }
        Ok(written)
    })
    .await
    .map_err(|e| ToolError::Failed(format!("download task failed: {e}")))?
    .map_err(ToolError::Failed)?;
    Ok(json!({"path": path.display().to_string(), "bytes": bytes}))
}
