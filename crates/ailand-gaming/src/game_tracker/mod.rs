//! Passive zero-polling foreground tracker via `SetWinEventHook` + `SHQueryUserNotificationState`.

mod classify;

use std::sync::atomic::{AtomicIsize, AtomicU32, AtomicU64, Ordering};
use std::sync::Mutex;

use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Module32FirstW, Module32NextW, MODULEENTRY32W, TH32CS_SNAPMODULE,
    TH32CS_SNAPMODULE32,
};
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, SetEvent, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::Shell::{SHQueryUserNotificationState, QUNS_RUNNING_D3D_FULL_SCREEN};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetForegroundWindow, GetWindowLongPtrW, GetWindowRect,
    GetWindowThreadProcessId, IsWindowVisible, IsZoomed, PostMessageW, EVENT_OBJECT_LOCATIONCHANGE,
    EVENT_OBJECT_NAMECHANGE, EVENT_OBJECT_SHOW, EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND,
    EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MOVESIZEEND, GWL_EXSTYLE, WINEVENT_OUTOFCONTEXT,
    WINEVENT_SKIPOWNPROCESS, WS_EX_TOOLWINDOW,
};

use classify::{classify_window_meta, DESKTOP_CLASSES};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ForegroundKind {
    Normal,
    TopEdgePeek,
    Game(String),
}

const LOCATION_CHANGE_DEBOUNCE_MS: u64 = 120;

static TARGET_HWND: AtomicIsize = AtomicIsize::new(0);
static NOTIFY_MSG: AtomicU32 = AtomicU32::new(0);
static FG_WAKE_EVENT: AtomicIsize = AtomicIsize::new(0);
static LAST_LOC_EVAL_MS: AtomicU64 = AtomicU64::new(0);
static CURRENT_KIND: Mutex<ForegroundKind> = Mutex::new(ForegroundKind::Normal);

/// Pure debounce gate for high-frequency `EVENT_OBJECT_LOCATIONCHANGE` callbacks.
fn should_eval_location_change(last_ms: u64, now_ms: u64, min_gap_ms: u64) -> bool {
    last_ms == 0 || now_ms.saturating_sub(last_ms) >= min_gap_ms
}

/// Registers an optional kernel event handle to signal on every foreground window switch
/// or foreground window title change (e.g. browser tab switch to a 2FA/login page).
/// Pass `0` BEFORE closing/dropping the event handle.
pub fn set_foreground_wake_event(event_raw: isize) {
    FG_WAKE_EVENT.store(event_raw, Ordering::Release);
}

fn signal_fg_wake_event() {
    let raw = FG_WAKE_EVENT.load(Ordering::Acquire);
    if raw != 0 {
        unsafe {
            let _ = SetEvent(HANDLE(raw as *mut _));
        }
    }
}

fn query_exe_path(hwnd: HWND) -> Option<String> {
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 || pid == GetCurrentProcessId() {
            return None;
        }
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            h,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(h);
        (ok.is_ok() && len > 0).then(|| String::from_utf16_lossy(&buf[..len as usize]))
    }
}

fn query_class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len > 0 { String::from_utf16_lossy(&buf[..len as usize]) } else { String::new() }
}

fn is_d3d_fullscreen_active() -> bool {
    unsafe { matches!(SHQueryUserNotificationState(), Ok(QUNS_RUNNING_D3D_FULL_SCREEN)) }
}

/// Best-effort borderless DX12/Vulkan/DX9 check (intentionally skips `d3d11.dll`/`dxgi.dll`
/// which Chromium/Electron/D2D viewers also load). Returns `false` on anti-cheat `ACCESS_DENIED`.
fn process_uses_dx12_or_vulkan(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    let Ok(snap) = (unsafe {
        CreateToolhelp32Snapshot(TH32CS_SNAPMODULE | TH32CS_SNAPMODULE32, pid)
    }) else {
        return false;
    };
    let mut entry = MODULEENTRY32W {
        dwSize: std::mem::size_of::<MODULEENTRY32W>() as u32,
        ..Default::default()
    };
    let mut found = false;
    if unsafe { Module32FirstW(snap, &mut entry) }.is_ok() {
        loop {
            let len = entry
                .szModule
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(entry.szModule.len());
            let name = String::from_utf16_lossy(&entry.szModule[..len]).to_ascii_lowercase();
            if matches!(
                name.as_str(),
                "d3d12.dll" | "d3d12core.dll" | "vulkan-1.dll" | "d3d9.dll"
            ) {
                found = true;
                break;
            }
            if unsafe { Module32NextW(snap, &mut entry) }.is_err() {
                break;
            }
        }
    }
    unsafe { let _ = CloseHandle(snap); }
    found
}

fn is_fullscreen_or_top_covering(hwnd: HWND, wr: RECT) -> (bool, bool) {
    let mon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    if !unsafe { GetMonitorInfoW(mon, &mut mi) }.as_bool() {
        return (false, false);
    }
    let mr = mi.rcMonitor;
    let fullscreen = wr.left <= mr.left + 2 && wr.top <= mr.top + 2 && wr.right >= mr.right - 2 && wr.bottom >= mr.bottom - 2;
    let center_x = (mr.left + mr.right) / 2;
    let covers_top_edge = wr.top <= mr.top + 12 && wr.left <= center_x - 100 && wr.right >= center_x + 100;
    (fullscreen, covers_top_edge)
}

fn classify_hwnd(hwnd: HWND) -> Option<ForegroundKind> {
    if !unsafe { IsWindowVisible(hwnd) }.as_bool() { return None; }
    let class_name = query_class_name(hwnd);
    if DESKTOP_CLASSES.contains(&class_name.to_ascii_lowercase().as_str()) {
        return Some(ForegroundKind::Normal);
    }
    let ex_style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
    if (ex_style & WS_EX_TOOLWINDOW.0) != 0 { return None; }
    let mut wr = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut wr) }.is_err() { return None; }
    if (wr.right - wr.left) < 240 || (wr.bottom - wr.top) < 140 { return None; }
    let path = query_exe_path(hwnd)?;
    let (fullscreen, covers_top_edge) = is_fullscreen_or_top_covering(hwnd, wr);
    let is_zoomed = unsafe { IsZoomed(hwnd) }.as_bool();
    let d3d_fullscreen = if fullscreen {
        if is_d3d_fullscreen_active() {
            true
        } else {
            let mut pid = 0u32;
            unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)); }
            process_uses_dx12_or_vulkan(pid)
        }
    } else {
        false
    };
    classify_window_meta(&class_name, &path, is_zoomed, fullscreen, covers_top_edge, d3d_fullscreen)
}

fn publish_kind(next: ForegroundKind) {
    let changed = CURRENT_KIND
        .lock()
        .map(|mut cur| {
            if *cur != next { *cur = next; true } else { false }
        })
        .unwrap_or(false);
    if changed {
        let target = TARGET_HWND.load(Ordering::Relaxed);
        let msg = NOTIFY_MSG.load(Ordering::Relaxed);
        if target != 0 && msg != 0 {
            unsafe { let _ = PostMessageW(Some(HWND(target as *mut _)), msg, WPARAM(0), LPARAM(0)); }
        }
    }
}

fn evaluate_and_notify(hwnd: HWND) {
    if let Some(next) = classify_hwnd(hwnd) {
        publish_kind(next);
    }
}

unsafe extern "system" fn win_event_proc(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    _id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if id_object != 0 { return; }
    if event == EVENT_SYSTEM_MINIMIZESTART {
        let fg = unsafe { GetForegroundWindow() };
        if fg.0.is_null() {
            publish_kind(ForegroundKind::Normal);
            return;
        }
        let cls = query_class_name(fg).to_ascii_lowercase();
        if DESKTOP_CLASSES.contains(&cls.as_str()) {
            publish_kind(ForegroundKind::Normal);
        } else {
            evaluate_and_notify(fg);
        }
        return;
    }
    if hwnd.0.is_null() { return; }
    if event == EVENT_OBJECT_NAMECHANGE {
        let fg = unsafe { GetForegroundWindow() };
        if !fg.0.is_null() && hwnd == fg {
            signal_fg_wake_event();
        }
        return;
    }
    if event == EVENT_OBJECT_LOCATIONCHANGE {
        let fg = unsafe { GetForegroundWindow() };
        if fg.0.is_null() || hwnd != fg {
            return;
        }
        let now_ms = unsafe { GetTickCount64() };
        let last_ms = LAST_LOC_EVAL_MS.load(Ordering::Relaxed);
        if should_eval_location_change(last_ms, now_ms, LOCATION_CHANGE_DEBOUNCE_MS)
            && LAST_LOC_EVAL_MS
                .compare_exchange(last_ms, now_ms, Ordering::Relaxed, Ordering::Relaxed)
                .is_ok()
        {
            evaluate_and_notify(hwnd);
        }
        return;
    }
    if matches!(
        event,
        EVENT_SYSTEM_FOREGROUND
            | EVENT_SYSTEM_MOVESIZEEND
            | EVENT_SYSTEM_MINIMIZEEND
            | EVENT_OBJECT_SHOW
    ) {
        let fg = unsafe { GetForegroundWindow() };
        if fg.0.is_null() || hwnd != fg {
            return;
        }
        if event == EVENT_SYSTEM_FOREGROUND {
            LAST_LOC_EVAL_MS.store(0, Ordering::Relaxed);
            signal_fg_wake_event();
        }
        evaluate_and_notify(hwnd);
    }
}

pub struct GameTracker {
    hooks: Vec<HWINEVENTHOOK>,
}

impl GameTracker {
    pub fn start(hwnd_raw: isize, notify_msg: u32) -> Option<Self> {
        if let Ok(mut cur) = CURRENT_KIND.lock() {
            *cur = ForegroundKind::Normal;
        }
        TARGET_HWND.store(hwnd_raw, Ordering::Relaxed);
        NOTIFY_MSG.store(notify_msg, Ordering::Relaxed);
        let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
        let mut hooks = Vec::with_capacity(7);
        unsafe {
            for (lo, hi) in [
                (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
                (EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZEEND),
                (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZESTART),
                (EVENT_SYSTEM_MINIMIZEEND, EVENT_SYSTEM_MINIMIZEEND),
                (EVENT_OBJECT_NAMECHANGE, EVENT_OBJECT_NAMECHANGE),
                (EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW),
                (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE),
            ] {
                let h = SetWinEventHook(lo, hi, None, Some(win_event_proc), 0, 0, flags);
                if !h.0.is_null() { hooks.push(h); }
            }
        }
        if hooks.is_empty() { return None; }
        let fg = unsafe { GetForegroundWindow() };
        if !fg.0.is_null() { evaluate_and_notify(fg); }
        Some(Self { hooks })
    }

    pub fn current_state(&self) -> ForegroundKind {
        CURRENT_KIND.lock().map(|g| g.clone()).unwrap_or(ForegroundKind::Normal)
    }

    /// Re-evaluates the current foreground HWND synchronously (catches games that transitioned
    /// from hidden/small to fullscreen after their initial `EVENT_SYSTEM_FOREGROUND`).
    pub fn recheck_foreground(&self) -> ForegroundKind {
        let fg = unsafe { GetForegroundWindow() };
        if !fg.0.is_null() {
            evaluate_and_notify(fg);
        }
        self.current_state()
    }

    pub fn current_game(&self) -> Option<String> {
        match self.current_state() {
            ForegroundKind::Game(name) => Some(name),
            _ => None,
        }
    }
}

impl Drop for GameTracker {
    fn drop(&mut self) {
        for h in self.hooks.drain(..) {
            if !h.0.is_null() { unsafe { let _ = UnhookWinEvent(h); } }
        }
        TARGET_HWND.store(0, Ordering::Relaxed);
        NOTIFY_MSG.store(0, Ordering::Relaxed);
        LAST_LOC_EVAL_MS.store(0, Ordering::Relaxed);
        if let Ok(mut cur) = CURRENT_KIND.lock() {
            *cur = ForegroundKind::Normal;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debounces_location_change_events() {
        assert!(should_eval_location_change(0, 1000, 120));
        assert!(!should_eval_location_change(1000, 1050, 120));
        assert!(!should_eval_location_change(1000, 1119, 120));
        assert!(should_eval_location_change(1000, 1120, 120));
    }
}
