//! Autostart at sign-in. Windows: HKCU Run registry key via reg.exe,
//! user-level, no admin. Other platforms: clear error.

#[cfg(windows)]
const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
#[cfg(windows)]
const VALUE_NAME: &str = "remote-pc-mcp-rs";

pub fn autostart_enabled() -> bool {
    #[cfg(windows)]
    {
        std::process::Command::new("reg")
            .args(["query", RUN_KEY, "/v", VALUE_NAME])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }
    #[cfg(not(windows))]
    {
        false
    }
}

pub fn set_autostart(enabled: bool) -> Result<String, String> {
    #[cfg(windows)]
    {
        if enabled {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let value = format!("\"{}\" run", exe.display());
            let out = std::process::Command::new("reg")
                .args([
                    "add", RUN_KEY, "/v", VALUE_NAME, "/t", "REG_SZ", "/d", &value, "/f",
                ])
                .output()
                .map_err(|e| format!("reg add: {e}"))?;
            if !out.status.success() {
                return Err(format!(
                    "reg add failed: {}",
                    String::from_utf8_lossy(&out.stderr)
                ));
            }
            Ok(format!("Autostart registered for sign-in: {value}"))
        } else {
            let out = std::process::Command::new("reg")
                .args(["delete", RUN_KEY, "/v", VALUE_NAME, "/f"])
                .output()
                .map_err(|e| format!("reg delete: {e}"))?;
            if out.status.success() {
                Ok("Autostart entry removed.".to_string())
            } else {
                Ok("No autostart entry found (already removed).".to_string())
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = enabled;
        Err("autostart is Windows-only; use your OS service manager".into())
    }
}
