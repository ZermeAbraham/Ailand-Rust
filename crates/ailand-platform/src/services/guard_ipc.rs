//! Read-only IPC helpers for `ailand-guard` (`%LOCALAPPDATA%\AilandGuard\state.json`).

use std::path::PathBuf;

use ailand_core::{parse_guard_state_json, GuardStatePayload};
use windows::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};

const WAIT_TIMEOUT_CODE: u32 = 258;

fn guard_state_path() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")?;
    Some(PathBuf::from(local).join("AilandGuard").join("state.json"))
}

/// Reads `%LOCALAPPDATA%\AilandGuard\state.json` if present (called only on IPC message or startup).
pub fn read_guard_state() -> Option<GuardStatePayload> {
    let path = guard_state_path()?;
    let raw = std::fs::read_to_string(path).ok()?;
    parse_guard_state_json(&raw)
}

/// Checks whether a reported `ailand-guard` PID is still alive (with ToolHelp fallback on `ACCESS_DENIED`).
pub fn is_guard_pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    unsafe {
        match OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            Ok(h) => {
                let alive = WaitForSingleObject(h, 0).0 == WAIT_TIMEOUT_CODE;
                let _ = CloseHandle(h);
                alive
            }
            Err(err) if err.code() == ERROR_ACCESS_DENIED.to_hresult() => {
                let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
                    return false;
                };
                let mut entry = PROCESSENTRY32W {
                    dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
                    ..Default::default()
                };
                let mut found = false;
                if Process32FirstW(snap, &mut entry).is_ok() {
                    loop {
                        if entry.th32ProcessID == pid {
                            found = true;
                            break;
                        }
                        if Process32NextW(snap, &mut entry).is_err() {
                            break;
                        }
                    }
                }
                let _ = CloseHandle(snap);
                found
            }
            Err(_) => false,
        }
    }
}

/// Returns `true` when `state.json` originates from a live guard PID (when present) and is fresh.
pub fn is_guard_payload_fresh(p: &GuardStatePayload, max_age_ms: u64) -> bool {
    if p.pid != 0 && !is_guard_pid_alive(p.pid) {
        return false;
    }
    if p.timestamp_ms != 0 {
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        if now_ms > 0 {
            if p.timestamp_ms > now_ms.saturating_add(60_000) {
                return false;
            }
            if now_ms.saturating_sub(p.timestamp_ms) > max_age_ms {
                return false;
            }
        }
    }
    true
}
