//! Discord desktop process lifecycle helpers: PID discovery, minimize, clean close
//! (`WM_CLOSE` + optional grace `TerminateProcess`), and instant process existence check.

use std::time::{Duration, Instant};

use windows::core::BOOL;
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, WPARAM};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowThreadProcessId, IsIconic, IsWindowVisible, PostMessageW, ShowWindow,
    SW_MINIMIZE, WM_CLOSE,
};

const DISCORD_EXES: &[&str] = &["discord.exe", "discordptb.exe", "discordcanary.exe"];

fn exe_name_from_entry(entry: &PROCESSENTRY32W) -> String {
    let len = entry
        .szExeFile
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(entry.szExeFile.len());
    String::from_utf16_lossy(&entry.szExeFile[..len]).to_ascii_lowercase()
}

/// Lists active PIDs for Discord Stable / PTB / Canary.
pub fn find_discord_pids() -> Vec<u32> {
    let mut pids = Vec::new();
    let Ok(snap) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
        return pids;
    };
    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    if unsafe { Process32FirstW(snap, &mut entry) }.is_ok() {
        loop {
            let pid = entry.th32ProcessID;
            if pid > 4 {
                let name = exe_name_from_entry(&entry);
                if DISCORD_EXES.contains(&name.as_str()) {
                    pids.push(pid);
                }
            }
            if unsafe { Process32NextW(snap, &mut entry) }.is_err() {
                break;
            }
        }
    }
    unsafe { let _ = CloseHandle(snap); }
    pids
}

/// One-shot zero-polling check whether `<stem>.exe` (case-insensitive) is currently running.
pub fn is_process_name_running(stem: &str) -> bool {
    let clean = stem.trim().trim_end_matches(".exe").trim_end_matches(".EXE").to_ascii_lowercase();
    if clean.is_empty() {
        return false;
    }
    let target = format!("{clean}.exe");
    let Ok(snap) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
        return false;
    };
    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut found = false;
    if unsafe { Process32FirstW(snap, &mut entry) }.is_ok() {
        loop {
            if entry.th32ProcessID > 4 && exe_name_from_entry(&entry) == target {
                found = true;
                break;
            }
            if unsafe { Process32NextW(snap, &mut entry) }.is_err() {
                break;
            }
        }
    }
    unsafe { let _ = CloseHandle(snap); }
    found
}

/// Minimizes visible Discord windows so auto-joining voice never covers fullscreen games.
pub fn minimize_discord_windows() -> usize {
    let pids = find_discord_pids();
    if pids.is_empty() {
        return 0;
    }
    struct Ctx<'a> {
        pids: &'a [u32],
        count: usize,
    }
    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        unsafe {
            if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
                return BOOL(1);
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            let ctx = &mut *(lparam.0 as *mut Ctx<'_>);
            if ctx.pids.contains(&pid) {
                let _ = ShowWindow(hwnd, SW_MINIMIZE);
                ctx.count += 1;
            }
        }
        BOOL(1)
    }
    let mut ctx = Ctx { pids: &pids, count: 0 };
    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut ctx as *mut Ctx<'_> as isize));
    }
    ctx.count
}

/// Sends `WM_CLOSE` to Discord windows, waits up to 1.2 s, and optionally terminates leftover
/// Electron tray processes when `force_after_grace` is true.
pub fn close_discord_cleanly(force_after_grace: bool) -> bool {
    let pids = find_discord_pids();
    if pids.is_empty() {
        return false;
    }
    unsafe extern "system" fn enum_close(hwnd: HWND, lparam: LPARAM) -> BOOL {
        unsafe {
            let pids = &*(lparam.0 as *const Vec<u32>);
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pids.contains(&pid) {
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
        BOOL(1)
    }
    unsafe {
        let _ = EnumWindows(Some(enum_close), LPARAM(&pids as *const Vec<u32> as isize));
    }
    let deadline = Instant::now() + Duration::from_millis(1_200);
    let mut leftover = find_discord_pids();
    while !leftover.is_empty() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
        leftover = find_discord_pids();
    }
    if leftover.is_empty() {
        return true;
    }
    if !force_after_grace {
        return false;
    }
    let mut killed_any = false;
    for pass in 0..2 {
        for pid in leftover {
            if let Ok(h) = unsafe { OpenProcess(PROCESS_TERMINATE, false, pid) } {
                if unsafe { TerminateProcess(h, 0) }.is_ok() {
                    killed_any = true;
                }
                unsafe { let _ = CloseHandle(h); }
            }
        }
        if pass == 0 {
            std::thread::sleep(Duration::from_millis(100));
            leftover = find_discord_pids();
            if leftover.is_empty() {
                break;
            }
        } else {
            break;
        }
    }
    killed_any
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_running_and_exited_process_live() {
        let mut child = std::process::Command::new("ping.exe")
            .args(["-n", "6", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .expect("spawn ping");
        std::thread::sleep(Duration::from_millis(100));
        assert!(is_process_name_running("ping.exe"));
        let _ = child.kill();
        let _ = child.wait();
        std::thread::sleep(Duration::from_millis(100));
        assert!(!is_process_name_running("ping.exe"));
    }
}
