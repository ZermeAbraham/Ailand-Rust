//! Zero-polling local IPC channel for universal Live Activities (`ailand.exe --activity ...`).
//! Uses atomic JSON file `%LOCALAPPDATA%\AilandNative\live_activity.json` + `PostMessageW`.

use std::fs;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ailand_core::{format_live_activity_json, parse_live_activity_json, LiveActivityPayload};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, PostMessageW, RegisterWindowMessageW,
};

pub fn live_activity_file_path() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("AilandNative").join("live_activity.json")
}

pub fn ailand_live_activity_msg() -> u32 {
    static MSG: OnceLock<u32> = OnceLock::new();
    *MSG.get_or_init(|| unsafe { RegisterWindowMessageW(w!("AilandNative_LiveActivity")) })
}

fn unix_now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn write_atomic(path: &PathBuf, content: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, content.as_bytes())?;
    for attempt in 0..5u64 {
        match fs::rename(&tmp, path) {
            Ok(()) => return Ok(()),
            Err(_) if attempt + 1 < 5 => std::thread::sleep(Duration::from_millis(8 * (attempt + 1))),
            Err(e) => {
                let _ = fs::remove_file(&tmp);
                return Err(e);
            }
        }
    }
    Ok(())
}

/// Sends a Live Activity update or clear command to the running `AilandNativeWindow`.
pub fn send_live_activity_cli(
    title: &str,
    progress: Option<u8>,
    ttl_secs: u64,
    clear: bool,
) -> Result<String, String> {
    let path = live_activity_file_path();
    let effective_ttl = if clear {
        1
    } else if progress == Some(100) {
        ttl_secs.clamp(2, 5)
    } else {
        ttl_secs.clamp(3, 3600)
    };
    let payload = LiveActivityPayload {
        title: title.trim().chars().take(64).collect(),
        progress: progress.map(|p| p.min(100)),
        ttl_secs: effective_ttl,
        clear,
        timestamp_ms: unix_now_ms(),
    };
    let json = format_live_activity_json(&payload);
    write_atomic(&path, &json).map_err(|e| format!("No se pudo escribir live_activity.json: {e}"))?;

    let notified = unsafe {
        if let Ok(hwnd) = FindWindowW(w!("AilandNativeWindow"), PCWSTR::null()) {
            if !hwnd.0.is_null() {
                let msg = ailand_live_activity_msg();
                if msg != 0 {
                    PostMessageW(Some(hwnd), msg, WPARAM(0), LPARAM(0)).is_ok()
                } else {
                    false
                }
            } else {
                false
            }
        } else {
            false
        }
    };
    if clear {
        Ok(format!("ACTIVITY_OK | clear=true | notified={notified}"))
    } else {
        let p = payload
            .progress
            .map(|v| format!("{v}%"))
            .unwrap_or_else(|| "indeterminate".into());
        Ok(format!(
            "ACTIVITY_OK | title=\"{}\" | progress={p} | ttl={}s | notified={notified}",
            payload.title, payload.ttl_secs
        ))
    }
}

pub fn read_live_activity_file() -> Option<LiveActivityPayload> {
    let path = live_activity_file_path();
    let raw = fs::read_to_string(path).ok()?;
    parse_live_activity_json(&raw)
}
