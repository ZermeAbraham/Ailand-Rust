//! Passive zero-polling foreground tracker via `SetWinEventHook`.
//! Distinguishes real games (`Game`), top-tab/maximized browsers & non-game fullscreen (`TopEdgePeek`),
//! and normal desktop windows (`Normal`). Ignores tool windows, small popups, and transient shells.

use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use std::sync::Mutex;

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId,
    IsWindowVisible, IsZoomed, PostMessageW, EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND,
    EVENT_SYSTEM_MOVESIZEEND, GWL_EXSTYLE, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
    WS_EX_TOOLWINDOW,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ForegroundKind {
    Normal,
    TopEdgePeek,
    Game(String),
}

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

const TOP_TAB_BROWSER_EXES: &[&str] = &[
    "chrome.exe", "msedge.exe", "firefox.exe", "brave.exe", "opera.exe", "opera_gx.exe",
    "vivaldi.exe", "arc.exe", "zen.exe", "librewolf.exe", "waterfox.exe", "thorium.exe",
    "floorp.exe", "windowsterminal.exe",
];

const TRANSIENT_SHELL_EXES: &[&str] = &[
    "searchhost.exe", "shellexperiencehost.exe", "startmenuexperiencehost.exe",
    "textinputhost.exe", "screenclippinghost.exe", "snippingtool.exe",
];

const NON_GAME_APP_EXES: &[&str] = &[
    "explorer.exe", "dwm.exe", "searchhost.exe", "shellexperiencehost.exe",
    "startmenuexperiencehost.exe", "applicationframehost.exe", "lockapp.exe",
    "textinputhost.exe", "chrome.exe", "msedge.exe", "firefox.exe", "brave.exe",
    "opera.exe", "opera_gx.exe", "vivaldi.exe", "arc.exe", "zen.exe",
    "librewolf.exe", "waterfox.exe", "thorium.exe", "floorp.exe",
    "code.exe", "cursor.exe", "devenv.exe", "windowsterminal.exe",
    "powershell.exe", "pwsh.exe", "cmd.exe", "vlc.exe", "mpv.exe",
    "spotify.exe", "applemusic.exe", "tidal.exe", "youtube music.exe",
    "foobar2000.exe", "musicbee.exe", "discord.exe", "slack.exe", "teams.exe",
    "ms-teams.exe", "telegram.exe", "whatsapp.exe", "obs64.exe", "notion.exe",
    "obsidian.exe", "winword.exe", "excel.exe", "powerpnt.exe", "photoshop.exe",
];

const GAME_DIR_MARKERS: &[&str] = &[
    r"\steamapps\common\",
    r"\epic games\",
    r"\xboxgames\",
    r"\gog galaxy\games\",
    r"\ubisoft\",
    r"\ea games\",
    r"\origin games\",
    r"\riot games\",
    r"\battle.net\",
];

static TARGET_HWND: AtomicIsize = AtomicIsize::new(0);
static NOTIFY_MSG: AtomicU32 = AtomicU32::new(0);
static CURRENT_KIND: Mutex<ForegroundKind> = Mutex::new(ForegroundKind::Normal);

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

fn is_fullscreen_or_top_covering(hwnd: HWND, wr: RECT) -> (bool, bool) {
    let mon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !unsafe { GetMonitorInfoW(mon, &mut mi) }.as_bool() {
        return (false, false);
    }
    let mr = mi.rcMonitor;
    let fullscreen = wr.left <= mr.left + 2
        && wr.top <= mr.top + 2
        && wr.right >= mr.right - 2
        && wr.bottom >= mr.bottom - 2;
    let center_x = (mr.left + mr.right) / 2;
    let covers_top_edge =
        wr.top <= mr.top + 12 && wr.left <= center_x - 100 && wr.right >= center_x + 100;
    (fullscreen, covers_top_edge)
}

/// Returns `None` for transient popups / tool windows / tiny dialogs so state never flickers.
fn classify_hwnd(hwnd: HWND) -> Option<ForegroundKind> {
    if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
        return None;
    }
    let ex_style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
    if (ex_style & WS_EX_TOOLWINDOW.0) != 0 {
        return None;
    }
    let mut wr = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut wr) }.is_err() {
        return None;
    }
    if (wr.right - wr.left) < 240 || (wr.bottom - wr.top) < 140 {
        return None;
    }
    let path = query_exe_path(hwnd)?;
    let low = path.to_ascii_lowercase();
    let exe_name = low.rsplit('\\').next().unwrap_or(&low);

    if TRANSIENT_SHELL_EXES.contains(&exe_name) {
        return None;
    }
    for (emu_exe, label) in KNOWN_EMULATORS {
        if exe_name == *emu_exe {
            return Some(ForegroundKind::Game((*label).to_string()));
        }
    }
    let is_non_game = NON_GAME_APP_EXES.contains(&exe_name);
    let in_game_dir = GAME_DIR_MARKERS.iter().any(|m| low.contains(m));
    let (fullscreen, covers_top_edge) = is_fullscreen_or_top_covering(hwnd, wr);

    if in_game_dir || (fullscreen && !is_non_game) {
        let stem = path
            .rsplit('\\')
            .next()
            .unwrap_or("Juego")
            .trim_end_matches(".exe")
            .trim_end_matches(".EXE");
        return Some(ForegroundKind::Game(stem.to_string()));
    }

    let is_zoomed = unsafe { IsZoomed(hwnd) }.as_bool();
    if fullscreen || (TOP_TAB_BROWSER_EXES.contains(&exe_name) && (is_zoomed || covers_top_edge)) {
        return Some(ForegroundKind::TopEdgePeek);
    }
    Some(ForegroundKind::Normal)
}

fn evaluate_and_notify(hwnd: HWND) {
    let Some(next) = classify_hwnd(hwnd) else {
        return;
    };
    let changed = if let Ok(mut cur) = CURRENT_KIND.lock() {
        if *cur != next {
            *cur = next;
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
            unsafe {
                let _ = PostMessageW(Some(HWND(target as *mut _)), msg, WPARAM(0), LPARAM(0));
            }
        }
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
    if hwnd.0.is_null() || id_object != 0 {
        return;
    }
    if matches!(
        event,
        EVENT_SYSTEM_FOREGROUND | EVENT_SYSTEM_MOVESIZEEND | EVENT_SYSTEM_MINIMIZEEND
    ) {
        evaluate_and_notify(hwnd);
    }
}

pub struct GameTracker {
    hooks: Vec<HWINEVENTHOOK>,
}

impl GameTracker {
    pub fn start(hwnd_raw: isize, notify_msg: u32) -> Option<Self> {
        TARGET_HWND.store(hwnd_raw, Ordering::Relaxed);
        NOTIFY_MSG.store(notify_msg, Ordering::Relaxed);
        let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
        let mut hooks = Vec::with_capacity(3);
        unsafe {
            for (lo, hi) in [
                (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
                (EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZEEND),
                (EVENT_SYSTEM_MINIMIZEEND, EVENT_SYSTEM_MINIMIZEEND),
            ] {
                let h = SetWinEventHook(lo, hi, None, Some(win_event_proc), 0, 0, flags);
                if !h.0.is_null() {
                    hooks.push(h);
                }
            }
        }
        if hooks.is_empty() {
            return None;
        }
        let fg = unsafe { GetForegroundWindow() };
        if !fg.0.is_null() {
            evaluate_and_notify(fg);
        }
        Some(Self { hooks })
    }

    pub fn current_state(&self) -> ForegroundKind {
        CURRENT_KIND
            .lock()
            .map(|g| g.clone())
            .unwrap_or(ForegroundKind::Normal)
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
            if !h.0.is_null() {
                unsafe {
                    let _ = UnhookWinEvent(h);
                }
            }
        }
        TARGET_HWND.store(0, Ordering::Relaxed);
    }
}
