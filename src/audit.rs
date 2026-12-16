use serde_json::json;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

/// Append-only JSON-lines audit log. One line per tools/call.
/// Never logs tokens, file contents, or command output.
pub struct AuditLog {
    file: Option<Mutex<std::fs::File>>,
}

impl AuditLog {
    pub fn open(path: Option<&PathBuf>) -> Result<AuditLog, String> {
        let file = match path {
            Some(p) => {
                if let Some(parent) = p.parent() {
                    if !parent.as_os_str().is_empty() {
                        std::fs::create_dir_all(parent)
                            .map_err(|e| format!("audit log dir {}: {e}", parent.display()))?;
                    }
                }
                let f = OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(p)
                    .map_err(|e| format!("audit log {}: {e}", p.display()))?;
                Some(Mutex::new(f))
            }
            None => None,
        };
        Ok(AuditLog { file })
    }

    pub fn record(
        &self,
        client: &str,
        tool: &str,
        outcome: &str,
        duration_ms: u128,
        command: Option<&str>,
    ) {
        let Some(file) = &self.file else { return };
        let mut entry = json!({
            "ts": utc_now_rfc3339(),
            "client": client,
            "tool": tool,
            "outcome": outcome,
            "duration_ms": duration_ms,
        });
        if let Some(cmd) = command {
            entry["command"] = json!(truncate(cmd, 200));
        }
        if let Ok(mut f) = file.lock() {
            let _ = writeln!(f, "{entry}");
            let _ = f.flush();
        }
    }
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let cut: String = s.chars().take(max).collect();
        format!("{cut}...")
    }
}

fn utc_now_rfc3339() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    format_rfc3339(secs)
}

/// Format unix seconds as RFC 3339 UTC without a date crate.
pub fn format_rfc3339(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let tod = secs.rem_euclid(86_400);
    let (h, m, s) = (tod / 3600, (tod % 3600) / 60, tod % 60);
    // Civil-from-days algorithm (Howard Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };
    format!("{year:04}-{month:02}-{d:02}T{h:02}:{m:02}:{s:02}Z")
}
