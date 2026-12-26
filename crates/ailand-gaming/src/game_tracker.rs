//! Passive zero-polling game/emulator foreground tracker via `SetWinEventHook`.

use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use std::sync::Mutex;

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowRect, GetWindowThreadProcessId, PostMessageW, EVENT_SYSTEM_FOREGROUND,
    WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
};

const KNOWN_EMULATORS: &[(&str, &str)] = &[
    ("pcsx2-qt.exe", "PCSX2"),
    ("rpcs3.exe", "RPCS3"),
    ("shadps4.exe", "shadPS4"),
    ("dolphin.exe", "Dolphin"),
    ("cemu.exe", "Cemu"),
    ("ryujinx.exe", "Ryujinx"),
    ("yuzu.exe", "Yuzu"),
    ("retroarch.exe", "RetroArch"),
    ("duckstation-qt-x64-releaseltcg.exe", "DuckStation"),
    ("ppssppwindows64.exe", "PPSSPP"),
    ("xenia.exe", "Xenia"),
    ("xenia_canary.exe", "Xenia Canary"),
    ("vita3k.exe", "Vita3K"),
];

const IGNORED_SHELL_EXES: &[&str] = &[
    "explorer.exe",
    "dwm.exe",
    "searchhost.exe",
    "shellexperiencehost.exe",
    "startmenuexperiencehost.exe",
    "applicationframehost.exe",
    "lockapp.exe",
    "textinputhost.exe",
    "chrome.exe",
    "msedge.exe",
    "firefox.exe",
    "brave.exe",
    "code.exe",
    "windowsterminal.exe",
    "powershell.exe",
    "vlc.exe",
    "mpv.exe",
    "spotify.exe",
];

static TARGET_HWND: AtomicIsize = AtomicIsize::new(0);
static NOTIFY_MSG: AtomicU32 = AtomicU32::new(0);
static ACTIVE_GAME: Mutex<Option<String>> = Mutex::new(None);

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
        if ok.is_ok() && len > 0 {
            Some(String::from_utf16_lossy(&buf[..len as usize]))
        } else {
            None
        }
    }
}

fn is_fullscreen_window(hwnd: HWND) -> bool {
    let mut wr = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut wr) }.is_err() {
        return false;
    }
    let mon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !unsafe { GetMonitorInfoW(mon, &mut mi) }.as_bool() {
        return false;
    }
    let mr = mi.rcMonitor;
    wr.left <= mr.left + 2
        && wr.top <= mr.top + 2
        && wr.right >= mr.right - 2
        && wr.bottom >= mr.bottom - 2
}

fn detect_game_for_hwnd(hwnd: HWND) -> Option<String> {
    let path = query_exe_path(hwnd)?;
    let low = path.to_ascii_lowercase();
    let exe_name = low.rsplit('\\').next().unwrap_or(&low);
    if IGNORED_SHELL_EXES.contains(&exe_name) {
        return None;
    }
    for (emu_exe, label) in KNOWN_EMULATORS {
        if exe_name == *emu_exe {
            return Some((*label).to_string());
        }
    }
    let in_game_dir = low.contains(r"\steamapps\common\")
        || low.contains(r"\epic games\")
        || low.contains(r"\xboxgames\")
        || low.contains(r"\gog galaxy\games\");
    if in_game_dir || is_fullscreen_window(hwnd) {
        let stem = path
            .rsplit('\\')
            .next()
            .unwrap_or("Juego")
            .trim_end_matches(".exe")
            .trim_end_matches(".EXE");
        return Some(stem.to_string());
    }
    None
}

unsafe extern "system" fn win_event_proc(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    _id_object: i32,
    _id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if event != EVENT_SYSTEM_FOREGROUND || hwnd.0.is_null() {
        return;
    }
    let detected = detect_game_for_hwnd(hwnd);
    let changed = if let Ok(mut g) = ACTIVE_GAME.lock() {
        if *g != detected {
            *g = detected;
            true
        } else {
            false
        }
    } else {
        false
    };
    if changed {
        let target = TARGET_HWND.load(Ordering::Relaxed);
        let msg = NOTIFY_MSG.load(Ordering::Relaxed);
        if target != 0 && msg != 0 {
            let _ = PostMessageW(Some(HWND(target as *mut _)), msg, WPARAM(0), LPARAM(0));
        }
    }
}

pub struct GameTracker {
    hook: HWINEVENTHOOK,
}

impl GameTracker {
    pub fn start(hwnd_raw: isize, notify_msg: u32) -> Option<Self> {
        TARGET_HWND.store(hwnd_raw, Ordering::Relaxed);
        NOTIFY_MSG.store(notify_msg, Ordering::Relaxed);
        let hook = unsafe {
            SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                None,
                Some(win_event_proc),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            )
        };
        if hook.0.is_null() {
            None
        } else {
            Some(Self { hook })
        }
    }

    pub fn current_game(&self) -> Option<String> {
        ACTIVE_GAME.lock().ok().and_then(|g| g.clone())
    }
}

impl Drop for GameTracker {
    fn drop(&mut self) {
        if !self.hook.0.is_null() {
            unsafe {
                let _ = UnhookWinEvent(self.hook);
            }
            self.hook = HWINEVENTHOOK::default();
        }
        TARGET_HWND.store(0, Ordering::Relaxed);
    }
}
