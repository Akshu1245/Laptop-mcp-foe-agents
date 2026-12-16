//! First-run setup shared by CLI and GUI: find or create the config.

use crate::config::{generate_token, Config};
use std::path::PathBuf;

pub fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn config_path() -> PathBuf {
    if let Ok(p) = std::env::var("REMOTE_PC_RS_CONFIG") {
        return PathBuf::from(p);
    }
    exe_dir().join("config.toml")
}

/// Load config, creating a simple-mode one on first run.
/// Returns (config, config_path, freshly_generated_token).
pub fn load_or_create_config() -> Result<(Config, PathBuf, Option<String>), String> {
    if let Some(cfg) = Config::from_env_token() {
        return Ok((cfg, PathBuf::from("(REMOTE_PC_RS_TOKEN env)"), None));
    }
    let path = config_path();
    if path.exists() {
        return Ok((Config::load(&path)?, path, None));
    }
    let token = generate_token();
    let audit = exe_dir().join("audit.log");
    let text = format!(
        "# remote-pc-mcp-rs config. Simple mode: one token, full access, no folder jail.\n\
         # Protect this file: whoever has the token controls this PC.\n\
         # For per-client tokens, profiles and folder jails, see config.example.toml.\n\
         bind = \"127.0.0.1\"\n\
         port = 8765\n\
         audit_log = {:?}\n\
         single_token = \"{token}\"\n",
        audit.display().to_string()
    );
    std::fs::write(&path, text).map_err(|e| format!("write {}: {e}", path.display()))?;
    Ok((Config::load(&path)?, path, Some(token)))
}
