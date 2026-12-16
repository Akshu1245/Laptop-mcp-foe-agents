use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub const ALL_TOOLS: &[&str] = &[
    "shell_exec",
    "start_process",
    "get_process_output",
    "kill_process",
    "read_file",
    "write_file",
    "list_directory",
    "system_info",
    "download_file",
    "take_screenshot",
    "click",
    "move_mouse",
    "type_text",
    "press_key",
    "scroll",
];

const STANDARD_TOOLS: &[&str] = &[
    "shell_exec",
    "start_process",
    "get_process_output",
    "kill_process",
    "read_file",
    "write_file",
    "list_directory",
    "system_info",
    "download_file",
];

const RESTRICTED_TOOLS: &[&str] = &["read_file", "list_directory", "system_info"];

#[derive(Debug, Clone, Deserialize)]
pub struct Config {
    #[serde(default = "default_bind")]
    pub bind: String,
    #[serde(default = "default_port")]
    pub port: u16,
    /// Append-only JSON-lines audit log. Omit to disable.
    pub audit_log: Option<PathBuf>,
    /// Simple mode: one token, one full-access client, no folder jail.
    /// Same ease as the original server's .env token. Stored in plain text
    /// in this file, so protect the file. For hashed per-client tokens,
    /// use [[clients]] instead.
    pub single_token: Option<String>,
    /// Access profile for the simple-mode client: full (default),
    /// standard, or restricted. The GUI selector writes this.
    pub profile: Option<String>,
    #[serde(default)]
    pub clients: Vec<Client>,
}

fn default_bind() -> String {
    "127.0.0.1".to_string()
}
fn default_port() -> u16 {
    8765
}

#[derive(Debug, Clone, Deserialize)]
pub struct Client {
    pub name: String,
    /// Hex SHA-256 of the client's token. Generate with `hash-token`.
    /// Not needed for the simple-mode client built from single_token.
    #[serde(default)]
    pub token_sha256: String,
    /// Preset: "full" (all tools, no jail), "standard" (shell/files/
    /// process/system in own folder), "restricted" (read/list/system,
    /// jailed, no shell). Explicit allowed_tools overrides the preset.
    pub profile: Option<String>,
    #[serde(default)]
    pub allowed_folders: Vec<PathBuf>,
    #[serde(default)]
    pub allowed_tools: Vec<String>,
    /// Canonicalized allowed_folders, filled at load.
    #[serde(skip)]
    pub jail_roots: Vec<PathBuf>,
    /// Decoded token hash, filled at load.
    #[serde(skip)]
    pub token_hash: [u8; 32],
    /// True when this client has no folder jail (full profile / simple mode).
    #[serde(skip)]
    pub no_jail: bool,
    /// True for the client built from single_token / env token.
    #[serde(skip)]
    pub is_simple: bool,
}

impl Client {
    pub fn full_access(name: &str, token: &str) -> Client {
        Client {
            name: name.to_string(),
            token_sha256: hash_token_hex(token),
            profile: Some("full".to_string()),
            allowed_folders: Vec::new(),
            allowed_tools: ALL_TOOLS.iter().map(|s| s.to_string()).collect(),
            jail_roots: Vec::new(),
            token_hash: Sha256::digest(token.as_bytes()).into(),
            no_jail: true,
            is_simple: true,
        }
    }

    pub fn may_use(&self, tool: &str) -> bool {
        self.allowed_tools.iter().any(|t| t == "*" || t == tool)
    }

    pub fn tool_count(&self) -> usize {
        if self.allowed_tools.iter().any(|t| t == "*") {
            ALL_TOOLS.len()
        } else {
            self.allowed_tools.len()
        }
    }
}

impl Config {
    pub fn load(path: &Path) -> Result<Config, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("cannot read config {}: {e}", path.display()))?;
        let mut cfg: Config =
            toml::from_str(&text).map_err(|e| format!("invalid config {}: {e}", path.display()))?;
        cfg.prepare()?;
        Ok(cfg)
    }

    /// Simple mode from the environment: REMOTE_PC_RS_TOKEN set means one
    /// full-access client, no config file needed.
    pub fn from_env_token() -> Option<Config> {
        let token = std::env::var("REMOTE_PC_RS_TOKEN").ok()?;
        if token.trim().is_empty() {
            return None;
        }
        let mut cfg = Config {
            bind: std::env::var("REMOTE_PC_RS_BIND").unwrap_or_else(|_| default_bind()),
            port: std::env::var("REMOTE_PC_RS_PORT")
                .ok()
                .and_then(|p| p.parse().ok())
                .unwrap_or_else(default_port),
            audit_log: std::env::var("REMOTE_PC_RS_AUDIT_LOG")
                .ok()
                .map(PathBuf::from),
            single_token: None,
            profile: None,
            clients: vec![Client::full_access("simple", token.trim())],
        };
        let _ = cfg.prepare();
        Some(cfg)
    }

    pub fn prepare(&mut self) -> Result<(), String> {
        if let Some(token) = self.single_token.clone() {
            if token.trim().is_empty() {
                return Err("single_token is empty".to_string());
            }
            if !self.clients.iter().any(|c| c.is_simple) {
                let mut simple = Client::full_access("simple", token.trim());
                if let Some(profile) = &self.profile {
                    simple.profile = Some(profile.clone());
                    simple.allowed_tools = Vec::new();
                    if profile != "full" {
                        if let Some(home) = home_dir() {
                            simple.allowed_folders = vec![home];
                        }
                    }
                }
                self.clients.insert(0, simple);
            }
        }
        if self.clients.is_empty() {
            return Err("config has no single_token and no [[clients]] entries".to_string());
        }
        for client in &mut self.clients {
            if client.token_hash == [0u8; 32] {
                client.token_hash = decode_hash(&client.token_sha256)
                    .map_err(|e| format!("client {}: {e}", client.name))?;
            }
            apply_profile(client)?;
            client.jail_roots = client
                .allowed_folders
                .iter()
                .map(|p| canonical_or_absolute(p))
                .collect();
        }
        Ok(())
    }

    /// Return the client whose token hash matches, compared in constant time.
    pub fn authenticate(&self, token: &str) -> Option<&Client> {
        let presented: [u8; 32] = Sha256::digest(token.as_bytes()).into();
        let mut found = None;
        for client in &self.clients {
            if ct_eq(&presented, &client.token_hash) {
                found = Some(client);
            }
        }
        found
    }
}

fn apply_profile(client: &mut Client) -> Result<(), String> {
    let Some(profile) = client.profile.as_deref() else {
        return Ok(());
    };
    let preset: &[&str] = match profile {
        "full" => {
            client.no_jail = true;
            ALL_TOOLS
        }
        "standard" => STANDARD_TOOLS,
        "restricted" => RESTRICTED_TOOLS,
        other => {
            return Err(format!(
                "client {}: unknown profile '{other}' (full, standard, restricted)",
                client.name
            ))
        }
    };
    if client.allowed_tools.is_empty() {
        client.allowed_tools = preset.iter().map(|s| s.to_string()).collect();
    }
    Ok(())
}

pub fn hash_token_hex(token: &str) -> String {
    let digest = Sha256::digest(token.as_bytes());
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// Random 64-character token from OS entropy.
pub fn generate_token() -> String {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).expect("OS entropy unavailable");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn decode_hash(hex: &str) -> Result<[u8; 32], String> {
    let hex = hex.trim();
    if hex.len() != 64 {
        return Err("token_sha256 must be 64 hex characters (run `hash-token`)".to_string());
    }
    let mut out = [0u8; 32];
    for (i, pair) in hex.as_bytes().chunks(2).enumerate() {
        let s = std::str::from_utf8(pair).map_err(|_| "token_sha256 is not hex".to_string())?;
        out[i] = u8::from_str_radix(s, 16).map_err(|_| "token_sha256 is not hex".to_string())?;
    }
    Ok(out)
}

fn ct_eq(a: &[u8; 32], b: &[u8; 32]) -> bool {
    let mut diff = 0u8;
    for i in 0..32 {
        diff |= a[i] ^ b[i];
    }
    diff == 0
}

/// Canonicalize if the path exists; otherwise keep the absolute lexical form.
/// A jail root that does not exist yet simply matches nothing until created.
pub fn canonical_or_absolute(path: &Path) -> PathBuf {
    if let Ok(c) = std::fs::canonicalize(path) {
        return c;
    }
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    }
}

pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
}

impl Config {
    /// Rewrite the config file from current state. Comments are not
    /// preserved; values are. Used by the GUI after profile/client edits.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let mut out = String::new();
        out.push_str("# remote-pc-mcp-rs config. Protect this file: tokens control this PC.\n");
        out.push_str(&format!("bind = {:?}\n", self.bind));
        out.push_str(&format!("port = {}\n", self.port));
        if let Some(audit) = &self.audit_log {
            out.push_str(&format!("audit_log = {:?}\n", audit.display().to_string()));
        }
        if let Some(profile) = &self.profile {
            out.push_str(&format!("profile = {:?}\n", profile));
        }
        if let Some(token) = &self.single_token {
            out.push_str(&format!("single_token = {:?}\n", token));
        }
        for client in self.clients.iter().filter(|c| !c.is_simple) {
            out.push_str("\n[[clients]]\n");
            out.push_str(&format!("name = {:?}\n", client.name));
            out.push_str(&format!("token_sha256 = {:?}\n", client.token_sha256));
            if let Some(profile) = &client.profile {
                out.push_str(&format!("profile = {:?}\n", profile));
            }
            if !client.allowed_folders.is_empty() {
                let folders: Vec<String> = client
                    .allowed_folders
                    .iter()
                    .map(|p| format!("{:?}", p.display().to_string()))
                    .collect();
                out.push_str(&format!("allowed_folders = [{}]\n", folders.join(", ")));
            }
            // Only write explicit tools when they differ from the preset.
            let preset: Vec<String> = match client.profile.as_deref() {
                Some("full") => ALL_TOOLS.iter().map(|s| s.to_string()).collect(),
                Some("standard") => STANDARD_TOOLS.iter().map(|s| s.to_string()).collect(),
                Some("restricted") => RESTRICTED_TOOLS.iter().map(|s| s.to_string()).collect(),
                _ => Vec::new(),
            };
            if client.allowed_tools != preset && !client.allowed_tools.is_empty() {
                let tools: Vec<String> = client
                    .allowed_tools
                    .iter()
                    .map(|t| format!("{t:?}"))
                    .collect();
                out.push_str(&format!("allowed_tools = [{}]\n", tools.join(", ")));
            }
        }
        std::fs::write(path, out).map_err(|e| format!("write {}: {e}", path.display()))
    }

    /// Apply a profile to the simple client live (GUI selector).
    pub fn set_simple_profile(&mut self, profile: &str) -> Result<(), String> {
        self.profile = Some(profile.to_string());
        for client in &mut self.clients {
            if client.is_simple {
                client.profile = Some(profile.to_string());
                client.allowed_tools = Vec::new();
                client.no_jail = false;
                if profile != "full" && client.allowed_folders.is_empty() {
                    if let Some(home) = home_dir() {
                        client.allowed_folders = vec![home];
                    }
                }
                apply_profile(client)?;
                client.jail_roots = client
                    .allowed_folders
                    .iter()
                    .map(|p| canonical_or_absolute(p))
                    .collect();
            }
        }
        Ok(())
    }
}
