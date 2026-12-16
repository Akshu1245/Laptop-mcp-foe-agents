//! Screen and input tools: take_screenshot, click, move_mouse, type_text,
//! press_key, scroll. Implemented on Windows via enigo + xcap. Other
//! platforms return a clear error result.

use crate::tools::{ToolError, ToolOutput};
use serde_json::{json, Value};

pub async fn call(name: &str, args: &Value) -> Result<ToolOutput, ToolError> {
    #[cfg(windows)]
    {
        let name = name.to_string();
        let args = args.clone();
        tokio::task::spawn_blocking(move || windows::call(&name, &args))
            .await
            .map_err(|e| ToolError::Failed(format!("input task failed: {e}")))?
    }
    #[cfg(not(windows))]
    {
        let _ = args;
        Err(ToolError::Failed(format!(
            "'{name}' needs a Windows desktop session; this server is running on {}",
            std::env::consts::OS
        )))
    }
}

pub fn base64_encode(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(TABLE[(n >> 18) as usize & 63] as char);
        out.push(TABLE[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

pub fn ok_json(value: Value) -> Result<ToolOutput, ToolError> {
    Ok(ToolOutput::Json(value))
}

pub fn screenshot_content(png: &[u8], width: u32, height: u32) -> ToolOutput {
    ToolOutput::Content(vec![
        json!({
            "type": "image",
            "data": base64_encode(png),
            "mimeType": "image/png",
        }),
        json!({
            "type": "text",
            "text": json!({"width": width, "height": height, "format": "png"}).to_string(),
        }),
    ])
}

#[cfg(windows)]
mod windows;
