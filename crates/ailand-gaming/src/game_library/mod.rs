//! Lazy Steam + Epic Games library scanner with 5-minute TTL cache and Playnite launcher.

mod covers;
mod epic;
mod steam;

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use ailand_core::GameEntry;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowThreadProcessId, IsIconic, IsWindowVisible, SetForegroundWindow,
    ShowWindow, SW_RESTORE, SW_SHOWNORMAL,
};

pub use covers::decode_game_cover_wic;

const LIBRARY_CACHE_TTL: Duration = Duration::from_secs(300);

fn library_cache() -> &'static Mutex<Option<(Instant, Vec<GameEntry>)>> {
    static CACHE: OnceLock<Mutex<Option<(Instant, Vec<GameEntry>)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

/// Scans Steam and Epic Games libraries and returns top entries sorted by recency & playtime.
pub fn scan_installed_games(max_games: usize) -> Vec<GameEntry> {
    let mut all = steam::scan_steam_games();
    all.extend(epic::scan_epic_games());
    all.sort_by(|a, b| {
        b.last_played
            .cmp(&a.last_played)
            .then_with(|| b.playtime_minutes.cmp(&a.playtime_minutes))
            .then_with(|| a.title.cmp(&b.title))
    });
    all.truncate(max_games);
    all
}

/// Returns cached installed games if fresh (< 5 min TTL), otherwise rescans disk once.
pub fn scan_installed_games_cached(max_games: usize, force_refresh: bool) -> Vec<GameEntry> {
    if !force_refresh {
        if let Ok(g) = library_cache().lock() {
            if let Some((at, ref list)) = *g {
                if at.elapsed() < LIBRARY_CACHE_TTL {
                    return list.iter().take(max_games).cloned().collect();
                }
            }
        }
    }
    let fresh = scan_installed_games(max_games.max(12));
    if let Ok(mut g) = library_cache().lock() {
        *g = Some((Instant::now(), fresh.clone()));
    }
    fresh.into_iter().take(max_games).collect()
}

pub fn find_playnite_exe(custom_path: &str) -> Option<PathBuf> {
    if !custom_path.trim().is_empty() {
        let p = PathBuf::from(custom_path.trim());
        if p.is_file() {
            return Some(p);
        }
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let base = PathBuf::from(local).join("Playnite");
        for name in ["Playnite.FullscreenApp.exe", "Playnite.DesktopApp.exe"] {
            let cand = base.join(name);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

pub fn launch_or_focus_playnite(custom_path: &str) -> (bool, String) {
    use windows::core::BOOL;
    use windows::Win32::Foundation::{HWND, LPARAM, TRUE};
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };

    struct FindCtx { found: Option<HWND> }
    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        if !unsafe { IsWindowVisible(hwnd) }.as_bool() { return TRUE; }
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)); }
        if pid != 0 {
            if let Ok(h) = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) } {
                let mut buf = [0u16; 512];
                let mut len = buf.len() as u32;
                let ok = unsafe {
                    QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, windows::core::PWSTR(buf.as_mut_ptr()), &mut len)
                };
                let _ = unsafe { windows::Win32::Foundation::CloseHandle(h) };
                if ok.is_ok() && len > 0 {
                    let s = String::from_utf16_lossy(&buf[..len as usize]).to_ascii_lowercase();
                    if s.contains("playnite.") {
                        let ctx = unsafe { &mut *(lparam.0 as *mut FindCtx) };
                        ctx.found = Some(hwnd);
                        return BOOL(0);
                    }
                }
            }
        }
        TRUE
    }

    let mut ctx = FindCtx { found: None };
    unsafe {
        let _ = EnumWindows(Some(enum_cb), LPARAM((&mut ctx as *mut FindCtx) as isize));
        if let Some(hwnd) = ctx.found {
            if IsIconic(hwnd).as_bool() { let _ = ShowWindow(hwnd, SW_RESTORE); }
            let _ = SetForegroundWindow(hwnd);
            return (true, "Playnite enfocado".into());
        }
    }
    let Some(exe) = find_playnite_exe(custom_path) else {
        return (false, "Playnite no encontrado".into());
    };
    let w_exe = HSTRING::from(exe.to_string_lossy().as_ref());
    unsafe {
        let _ = ShellExecuteW(None, w!("open"), PCWSTR(w_exe.as_ptr()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
    }
    (true, "Iniciando Playnite…".into())
}

pub fn launch_game(entry: &GameEntry) -> bool {
    if entry.launch_uri.is_empty() { return false; }
    let w_uri = HSTRING::from(&entry.launch_uri);
    unsafe {
        ShellExecuteW(None, w!("open"), PCWSTR(w_uri.as_ptr()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL).0 as isize > 32
    }
}
