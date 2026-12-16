//! Windows screen/input implementation via enigo + xcap.
//! Compile-checked for x86_64-pc-windows-gnu from Linux; real desktop
//! behavior verifies on the laptop after deploy approval.

use super::{ok_json, screenshot_content};
use crate::tools::{ToolError, ToolOutput};
use enigo::{Axis, Button, Coordinate, Direction, Enigo, Key, Keyboard, Mouse, Settings};
use serde_json::{json, Value};
use std::io::Cursor;

fn failed<T>(msg: impl Into<String>) -> Result<T, ToolError> {
    Err(ToolError::Failed(msg.into()))
}

fn enigo() -> Result<Enigo, ToolError> {
    Enigo::new(&Settings::default())
        .map_err(|e| ToolError::Failed(format!("input init failed: {e:?}")))
}

fn arg_i32(args: &Value, key: &str) -> Result<i32, ToolError> {
    args.get(key)
        .and_then(Value::as_i64)
        .map(|v| v as i32)
        .ok_or_else(|| ToolError::Failed(format!("missing integer argument '{key}'")))
}

pub fn call(name: &str, args: &Value) -> Result<ToolOutput, ToolError> {
    match name {
        "take_screenshot" => screenshot(),
        "click" => {
            let (x, y) = (arg_i32(args, "x")?, arg_i32(args, "y")?);
            let button = match args.get("button").and_then(Value::as_str) {
                None | Some("left") => Button::Left,
                Some("right") => Button::Right,
                Some("middle") => Button::Middle,
                Some(other) => return failed(format!("unknown button '{other}'")),
            };
            let mut e = enigo()?;
            e.move_mouse(x, y, Coordinate::Abs)
                .map_err(|err| ToolError::Failed(format!("move_mouse: {err:?}")))?;
            e.button(button, Direction::Click)
                .map_err(|err| ToolError::Failed(format!("click: {err:?}")))?;
            ok_json(json!({"clicked": true, "x": x, "y": y}))
        }
        "move_mouse" => {
            let (x, y) = (arg_i32(args, "x")?, arg_i32(args, "y")?);
            enigo()?
                .move_mouse(x, y, Coordinate::Abs)
                .map_err(|err| ToolError::Failed(format!("move_mouse: {err:?}")))?;
            ok_json(json!({"moved": true, "x": x, "y": y}))
        }
        "type_text" => {
            let text = args
                .get("text")
                .and_then(Value::as_str)
                .ok_or_else(|| ToolError::Failed("missing string argument 'text'".into()))?;
            enigo()?
                .text(text)
                .map_err(|err| ToolError::Failed(format!("type_text: {err:?}")))?;
            ok_json(json!({"typed": true, "chars": text.chars().count()}))
        }
        "press_key" => {
            let combo = args
                .get("key")
                .and_then(Value::as_str)
                .ok_or_else(|| ToolError::Failed("missing string argument 'key'".into()))?;
            press_combo(combo)?;
            ok_json(json!({"pressed": combo}))
        }
        "scroll" => {
            let (x, y) = (arg_i32(args, "x")?, arg_i32(args, "y")?);
            let delta = match args.get("delta").and_then(Value::as_i64) {
                Some(d) => d as i32,
                None => {
                    let amount = args.get("amount").and_then(Value::as_i64).unwrap_or(3) as i32;
                    match args.get("direction").and_then(Value::as_str) {
                        Some("up") => -amount.abs(),
                        _ => amount.abs(),
                    }
                }
            };
            let mut e = enigo()?;
            e.move_mouse(x, y, Coordinate::Abs)
                .map_err(|err| ToolError::Failed(format!("move_mouse: {err:?}")))?;
            e.scroll(delta, Axis::Vertical)
                .map_err(|err| ToolError::Failed(format!("scroll: {err:?}")))?;
            ok_json(json!({"scrolled": true, "x": x, "y": y, "delta": delta}))
        }
        _ => failed(format!("unknown input tool '{name}'")),
    }
}

fn screenshot() -> Result<ToolOutput, ToolError> {
    let monitors =
        xcap::Monitor::all().map_err(|e| ToolError::Failed(format!("list monitors: {e}")))?;
    let monitor = monitors
        .iter()
        .find(|m| m.is_primary())
        .or_else(|| monitors.first())
        .ok_or_else(|| ToolError::Failed("no monitors found".into()))?;
    let image = monitor
        .capture_image()
        .map_err(|e| ToolError::Failed(format!("capture screenshot: {e}")))?;
    let (width, height) = (image.width(), image.height());
    let mut png = Vec::new();
    image
        .write_to(&mut Cursor::new(&mut png), xcap::image::ImageFormat::Png)
        .map_err(|e| ToolError::Failed(format!("encode png: {e}")))?;
    Ok(screenshot_content(&png, width, height))
}

fn press_combo(combo: &str) -> Result<(), ToolError> {
    let parts: Vec<&str> = combo.split('+').map(str::trim).collect();
    if parts.is_empty() || parts.iter().any(|p| p.is_empty()) {
        return failed(format!("invalid key combo '{combo}'"));
    }
    let (modifiers, key_part) = parts.split_at(parts.len() - 1);
    let mut e = enigo()?;
    let mut held: Vec<Key> = Vec::new();
    for m in modifiers {
        let key = parse_key(m)?;
        e.key(key, Direction::Press)
            .map_err(|err| ToolError::Failed(format!("press {m}: {err:?}")))?;
        held.push(key);
    }
    let result = parse_key(key_part[0]).and_then(|key| {
        e.key(key, Direction::Click)
            .map_err(|err| ToolError::Failed(format!("press {}: {err:?}", key_part[0])))
    });
    for key in held.iter().rev() {
        let _ = e.key(*key, Direction::Release);
    }
    result
}

fn parse_key(name: &str) -> Result<Key, ToolError> {
    let lower = name.to_ascii_lowercase();
    let key = match lower.as_str() {
        "ctrl" | "control" => Key::Control,
        "alt" => Key::Alt,
        "shift" => Key::Shift,
        "win" | "windows" | "meta" | "super" | "cmd" => Key::Meta,
        "enter" | "return" => Key::Return,
        "esc" | "escape" => Key::Escape,
        "tab" => Key::Tab,
        "space" => Key::Space,
        "backspace" => Key::Backspace,
        "delete" | "del" => Key::Delete,
        "insert" | "ins" => Key::Insert,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" | "pgup" => Key::PageUp,
        "pagedown" | "pgdn" => Key::PageDown,
        "up" => Key::UpArrow,
        "down" => Key::DownArrow,
        "left" => Key::LeftArrow,
        "right" => Key::RightArrow,
        "capslock" => Key::CapsLock,
        "numlock" => Key::Numlock,
        "scrolllock" => Key::Scroll,
        "pause" => Key::Pause,
        "menu" | "apps" => Key::Apps,
        "volumeup" => Key::VolumeUp,
        "volumedown" => Key::VolumeDown,
        "volumemute" | "mute" => Key::VolumeMute,
        _ => {
            if let Some(n) = lower
                .strip_prefix('f')
                .and_then(|s| s.parse::<u8>().ok())
                .filter(|n| (1..=12).contains(n))
            {
                match n {
                    1 => Key::F1,
                    2 => Key::F2,
                    3 => Key::F3,
                    4 => Key::F4,
                    5 => Key::F5,
                    6 => Key::F6,
                    7 => Key::F7,
                    8 => Key::F8,
                    9 => Key::F9,
                    10 => Key::F10,
                    11 => Key::F11,
                    _ => Key::F12,
                }
            } else if lower.chars().count() == 1 {
                Key::Unicode(lower.chars().next().expect("one char"))
            } else {
                return failed(format!("unknown key '{name}'"));
            }
        }
    };
    Ok(key)
}
