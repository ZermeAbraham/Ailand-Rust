//! Read-only Smooth presence watcher (`PROCESS_SYNCHRONIZE`, 0% CPU while running)
//! + live `%LOCALAPPDATA%\Smooth\config.toml` accent reader + `ailand-guard` `state.json` reader.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};

use ailand_core::{
    parse_guard_state_json, parse_smooth_config_toml, ColorRgba, GuardStatePayload,
};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_IO_PENDING, HANDLE, HWND, LPARAM, WAIT_OBJECT_0, WPARAM,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadDirectoryChangesW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED,
    FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Threading::{
    CreateEventW, OpenProcess, ResetEvent, SetEvent, WaitForMultipleObjects, INFINITE,
    PROCESS_SYNCHRONIZE,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

const SMOOTH_ABSENT_CHECK_MS: u32 = 5_000;

#[derive(Debug, Clone, PartialEq)]
pub struct SmoothBridgeEvent {
    pub running: bool,
    pub accent: Option<ColorRgba>,
    pub bar_edge: String,
}

fn smooth_config_path() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")?;
    Some(PathBuf::from(local).join("Smooth").join("config.toml"))
}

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

fn read_smooth_config(path: &Path) -> (Option<ColorRgba>, String) {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return (None, String::new());
    };
    let snap = parse_smooth_config_toml(&raw);
    (snap.accent, snap.bar_edge)
}

fn find_smooth_pid() -> Option<u32> {
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut found = None;
        if Process32FirstW(snap, &mut entry).is_ok() {
            loop {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
                if name.eq_ignore_ascii_case("smooth.exe") {
                    found = Some(entry.th32ProcessID);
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
}

pub struct SmoothBridgeService {
    rx: Receiver<SmoothBridgeEvent>,
    stop_event: HANDLE,
    wake_event: HANDLE,
    worker: Option<JoinHandle<()>>,
}

unsafe impl Send for SmoothBridgeService {}

impl SmoothBridgeService {
    pub fn start(hwnd_raw: isize, notify_msg: u32) -> Option<Self> {
        let stop_event = unsafe { CreateEventW(None, true, false, None).ok()? };
        let wake_event = unsafe { CreateEventW(None, true, false, None).ok() }.or_else(|| {
            unsafe { let _ = CloseHandle(stop_event); }
            None
        })?;
        let stop_raw = stop_event.0 as isize;
        let wake_raw = wake_event.0 as isize;
        let (tx, rx) = mpsc::channel();
        let worker = match thread::Builder::new()
            .name("ailand-smooth-bridge".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                run_bridge_loop(
                    hwnd_raw,
                    notify_msg,
                    HANDLE(stop_raw as *mut _),
                    HANDLE(wake_raw as *mut _),
                    tx,
                );
            }) {
            Ok(h) => h,
            Err(_) => {
                unsafe {
                    let _ = CloseHandle(wake_event);
                    let _ = CloseHandle(stop_event);
                }
                return None;
            }
        };
        Some(Self {
            rx,
            stop_event,
            wake_event,
            worker: Some(worker),
        })
    }

    pub fn wake(&self) {
        unsafe { let _ = SetEvent(self.wake_event); }
    }

    pub fn drain(&self) -> Vec<SmoothBridgeEvent> {
        self.rx.try_iter().collect()
    }
}

impl Drop for SmoothBridgeService {
    fn drop(&mut self) {
        unsafe {
            let _ = SetEvent(self.stop_event);
            let _ = SetEvent(self.wake_event);
        }
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
        unsafe {
            let _ = CloseHandle(self.wake_event);
            let _ = CloseHandle(self.stop_event);
        }
    }
}

fn post_bridge(hwnd_raw: isize, msg: u32) {
    if hwnd_raw != 0 && msg != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(hwnd_raw as *mut _)), msg, WPARAM(0), LPARAM(0));
        }
    }
}

fn run_bridge_loop(
    hwnd_raw: isize,
    notify_msg: u32,
    stop_event: HANDLE,
    wake_event: HANDLE,
    tx: Sender<SmoothBridgeEvent>,
) {
    let cfg_path = smooth_config_path();
    let mut last_event: Option<SmoothBridgeEvent> = None;

    let mut emit = |ev: SmoothBridgeEvent| {
        if last_event.as_ref() != Some(&ev) {
            last_event = Some(ev.clone());
            let _ = tx.send(ev);
            post_bridge(hwnd_raw, notify_msg);
        }
    };

    loop {
        if let Some(pid) = find_smooth_pid() {
            let (accent, bar_edge) = cfg_path
                .as_deref()
                .map(read_smooth_config)
                .unwrap_or((None, String::new()));
            emit(SmoothBridgeEvent {
                running: true,
                accent,
                bar_edge,
            });

            let h_proc = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid).ok() };
            let Some(hp) = h_proc else {
                let handles = [stop_event, wake_event];
                let res = unsafe { WaitForMultipleObjects(&handles, false, SMOOTH_ABSENT_CHECK_MS) };
                if res == WAIT_OBJECT_0 {
                    break;
                }
                unsafe { let _ = ResetEvent(wake_event); }
                continue;
            };

            // Watch `%LOCALAPPDATA%\Smooth` for read-only config.toml accent reloads (0% CPU).
            let h_dir = cfg_path
                .as_deref()
                .and_then(Path::parent)
                .filter(|p| p.is_dir())
                .and_then(|dir| {
                    let mut wide: Vec<u16> = dir.to_string_lossy().encode_utf16().collect();
                    wide.push(0);
                    unsafe {
                        CreateFileW(
                            PCWSTR(wide.as_ptr()),
                            FILE_LIST_DIRECTORY.0,
                            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                            None,
                            OPEN_EXISTING,
                            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
                            None,
                        )
                        .ok()
                    }
                });
            let io_event = if h_dir.is_some() {
                unsafe { CreateEventW(None, true, false, None).ok() }
            } else {
                None
            };
            let mut buf_u32 = vec![0u32; 256];
            // Heap-pin `OVERLAPPED` outside the loop so the kernel pointer NEVER moves after `ReadDirectoryChangesW`.
            let mut ov = Box::new(OVERLAPPED::default());

            loop {
                let mut io_pending = false;
                if let (Some(hd), Some(ie)) = (h_dir, io_event) {
                    unsafe { let _ = ResetEvent(ie); }
                    *ov = OVERLAPPED {
                        hEvent: ie,
                        ..Default::default()
                    };
                    let mut ret = 0u32;
                    let r = unsafe {
                        ReadDirectoryChangesW(
                            hd,
                            buf_u32.as_mut_ptr().cast(),
                            (buf_u32.len() * 4) as u32,
                            false,
                            FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_SIZE,
                            Some(&mut ret),
                            Some(&mut *ov),
                            None,
                        )
                    };
                    if r.is_ok() || unsafe { GetLastError() } == ERROR_IO_PENDING {
                        io_pending = true;
                    }
                }

                let wait_res = if let (Some(ie), true) = (io_event, io_pending) {
                    let handles = [stop_event, wake_event, hp, ie];
                    unsafe { WaitForMultipleObjects(&handles, false, INFINITE) }
                } else {
                    let handles = [stop_event, wake_event, hp];
                    unsafe { WaitForMultipleObjects(&handles, false, INFINITE) }
                };

                if let (Some(hd), true) = (h_dir, io_pending) {
                    if wait_res.0 != WAIT_OBJECT_0.0 + 3 {
                        unsafe {
                            let _ = CancelIoEx(hd, Some(&*ov));
                            let mut n = 0u32;
                            let _ = GetOverlappedResult(hd, &*ov, &mut n, true);
                        }
                    } else {
                        let mut n = 0u32;
                        let _ = unsafe { GetOverlappedResult(hd, &*ov, &mut n, false) };
                    }
                }

                if wait_res == WAIT_OBJECT_0 {
                    if let Some(ie) = io_event { unsafe { let _ = CloseHandle(ie); } }
                    if let Some(hd) = h_dir { unsafe { let _ = CloseHandle(hd); } }
                    unsafe { let _ = CloseHandle(hp); }
                    return;
                }
                if wait_res.0 == WAIT_OBJECT_0.0 + 3 {
                    // config.toml (or sibling file) updated — re-read accent/edge read-only.
                    let (accent, bar_edge) = cfg_path
                        .as_deref()
                        .map(read_smooth_config)
                        .unwrap_or((None, String::new()));
                    emit(SmoothBridgeEvent {
                        running: true,
                        accent,
                        bar_edge,
                    });
                    continue;
                }
                unsafe { let _ = ResetEvent(wake_event); }
                // Either wake_event or smooth.exe exited (`WAIT_OBJECT_0 + 2`).
                break;
            }

            if let Some(ie) = io_event { unsafe { let _ = CloseHandle(ie); } }
            if let Some(hd) = h_dir { unsafe { let _ = CloseHandle(hd); } }
            unsafe { let _ = CloseHandle(hp); }
            continue;
        }

        emit(SmoothBridgeEvent {
            running: false,
            accent: None,
            bar_edge: String::new(),
        });
        let handles = [stop_event, wake_event];
        let res = unsafe { WaitForMultipleObjects(&handles, false, SMOOTH_ABSENT_CHECK_MS) };
        if res == WAIT_OBJECT_0 {
            break;
        }
        unsafe { let _ = ResetEvent(wake_event); }
    }
}

/// Checks whether a reported `ailand-guard` PID is still alive (with ToolHelp fallback on `ACCESS_DENIED`).
pub fn is_guard_pid_alive(pid: u32) -> bool {
    use windows::Win32::Foundation::ERROR_ACCESS_DENIED;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
    };
    const WAIT_TIMEOUT_CODE: u32 = 258;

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
pub fn is_guard_payload_fresh(p: &ailand_core::GuardStatePayload, max_age_ms: u64) -> bool {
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn smooth_bridge_drop_completes_without_deadlock() {
        let svc = SmoothBridgeService::start(0, 0).expect("start smooth bridge");
        std::thread::sleep(Duration::from_millis(120));
        let t0 = Instant::now();
        drop(svc);
        assert!(
            t0.elapsed() < Duration::from_secs(2),
            "SmoothBridgeService::drop took too long: {:?}",
            t0.elapsed()
        );
    }
}
