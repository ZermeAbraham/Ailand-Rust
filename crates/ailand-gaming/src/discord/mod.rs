//! Lazy Discord Local RPC helpers (`\\.\pipe\discord-ipc-*`), OAuth2, process launch/focus,
//! channel URL parsing, and game trigger matching. Zero threads and 0 MB RAM when idle.

pub mod commands;
pub mod events;
pub mod invite;
pub mod ipc;
pub mod oauth;
pub mod process;
pub mod service;
mod worker;
mod worker_auth;

use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Default competitive/voice game triggers (1:1 parity with Python `discord_ipc.py`).
pub const DEFAULT_DISCORD_TRIGGER_GAMES: &str = "cs2.exe, valorant-win64-shipping.exe, valorant.exe, overwatch.exe, r5apex.exe, fortniteclient-win64-shipping.exe, league of legends.exe, dota2.exe, rocketleague.exe, helldivers2.exe, rainbowsix.exe";

use windows::core::{BOOL, HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::Storage::FileSystem::{FindClose, FindFirstFileW, WIN32_FIND_DATAW};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic,
    IsWindowVisible, SetForegroundWindow, ShowWindow, SW_RESTORE, SW_SHOWNORMAL,
};

pub use events::{DiscordCmd, DiscordConfig, DiscordEvent};
pub use invite::{extract_discord_invite_code, resolve_discord_invite, ResolvedDiscordInvite};
pub use ipc::DiscordIpcClient;
pub use oauth::DiscordTokens;
pub use process::{
    close_discord_cleanly, find_discord_pids, is_process_name_running, minimize_discord_windows,
};
pub use service::DiscordService;

/// Probes whether a local Discord desktop client IPC pipe exists WITHOUT opening it (zero churn).
pub fn is_discord_ipc_available() -> bool {
    let pattern = HSTRING::from(r"\\.\pipe\discord-ipc-*");
    let mut data = WIN32_FIND_DATAW::default();
    unsafe {
        if let Ok(h) = FindFirstFileW(PCWSTR(pattern.as_ptr()), &mut data) {
            let _ = FindClose(h);
            return true;
        }
    }
    false
}

/// Finds `Update.exe` for Discord Stable / PTB / Canary under `%LOCALAPPDATA%`.
pub fn find_discord_update_exe() -> Option<(PathBuf, &'static str)> {
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)?;
    for (dir, exe) in [
        ("Discord", "Discord.exe"),
        ("DiscordPTB", "DiscordPTB.exe"),
        ("DiscordCanary", "DiscordCanary.exe"),
    ] {
        let up = local.join(dir).join("Update.exe");
        if up.is_file() {
            return Some((up, exe));
        }
    }
    None
}

fn parse_app_semver(name: &str) -> Vec<u32> {
    name.strip_prefix("app-")
        .unwrap_or(name)
        .split('.')
        .map(|part| part.parse::<u32>().unwrap_or(0))
        .collect()
}

/// Finds newest direct `app-*\Discord.exe` under `%LOCALAPPDATA%` (skips slow Squirrel `Update.exe`).
pub fn find_discord_direct_exe() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)?;
    for (dir, exe) in [
        ("Discord", "Discord.exe"),
        ("DiscordPTB", "DiscordPTB.exe"),
        ("DiscordCanary", "DiscordCanary.exe"),
    ] {
        let base = local.join(dir);
        let Ok(entries) = std::fs::read_dir(&base) else {
            continue;
        };
        let mut dirs: Vec<PathBuf> = entries
            .filter_map(|e| e.ok().map(|x| x.path()))
            .filter(|p| {
                p.is_dir()
                    && p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.starts_with("app-"))
                    && p.join(exe).is_file()
            })
            .collect();
        dirs.sort_by(|a, b| {
            let na = a.file_name().and_then(|n| n.to_str()).unwrap_or("");
            let nb = b.file_name().and_then(|n| n.to_str()).unwrap_or("");
            parse_app_semver(na).cmp(&parse_app_semver(nb)).then_with(|| na.cmp(nb))
        });
        if let Some(best) = dirs.pop() {
            return Some(best.join(exe));
        }
    }
    None
}

/// Launches Discord minimized directly via `app-*\Discord.exe` (fast, 2–4 s) with `Update.exe` fallback.
pub fn launch_discord_minimized() -> bool {
    if let Some(exe) = find_discord_direct_exe() {
        if Command::new(exe)
            .arg("--start-minimized")
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .is_ok()
        {
            return true;
        }
    }
    let Some((update_exe, proc_name)) = find_discord_update_exe() else {
        return false;
    };
    Command::new(update_exe)
        .args(["--processStart", proc_name, "--process-start-args", "--start-minimized"])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .is_ok()
}

/// Brings an open Discord window (strictly owned by a Discord PID) to the foreground.
pub fn focus_discord_window() -> bool {
    let pids = find_discord_pids();
    if pids.is_empty() {
        return false;
    }
    struct Ctx<'a> {
        pids: &'a [u32],
        found: HWND,
    }
    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        unsafe {
            if !IsWindowVisible(hwnd).as_bool() {
                return BOOL(1);
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            let ctx = &mut *(lparam.0 as *mut Ctx<'_>);
            if !ctx.pids.contains(&pid) {
                return BOOL(1);
            }
            let len = GetWindowTextLengthW(hwnd);
            if len <= 0 || len > 256 {
                return BOOL(1);
            }
            let mut buf = vec![0u16; (len + 1) as usize];
            let n = GetWindowTextW(hwnd, &mut buf);
            if n > 0 {
                let title = String::from_utf16_lossy(&buf[..n as usize]).to_ascii_lowercase();
                if title.ends_with(" - discord") || title == "discord" {
                    ctx.found = hwnd;
                    return BOOL(0);
                }
            }
        }
        BOOL(1)
    }
    let mut ctx = Ctx { pids: &pids, found: HWND::default() };
    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut ctx as *mut Ctx<'_> as isize));
        if !ctx.found.0.is_null() {
            if IsIconic(ctx.found).as_bool() {
                let _ = ShowWindow(ctx.found, SW_RESTORE);
            }
            let _ = SetForegroundWindow(ctx.found);
            return true;
        }
    }
    false
}

/// Parses `(guild_id, channel_id)` from `https://discord.com/channels/<g>/<c>` or `discord://`.
pub fn parse_discord_channel_url(url: &str) -> Option<(String, String)> {
    let clean = url.trim();
    let idx = clean.to_ascii_lowercase().find("/channels/")?;
    let rest = &clean[idx + "/channels/".len()..];
    let mut parts = rest.split('/').filter(|s| !s.is_empty());
    let guild = parts.next()?.trim();
    let chan = parts.next()?.split(['?', '#']).next()?.trim();
    if guild.bytes().all(|b| b.is_ascii_digit()) && chan.bytes().all(|b| b.is_ascii_digit()) {
        Some((guild.to_string(), chan.to_string()))
    } else {
        None
    }
}

/// Parses a target voice channel ID from either a `/channels/<g>/<c>` URL or a bare snowflake ID.
pub fn parse_discord_channel_target(input: &str) -> Option<String> {
    if let Some((_g, c)) = parse_discord_channel_url(input) {
        return Some(c);
    }
    let clean = input.trim();
    if (15..=22).contains(&clean.len()) && clean.bytes().all(|b| b.is_ascii_digit()) {
        Some(clean.to_string())
    } else {
        None
    }
}

/// Detects invite links (`discord.gg/...` or `discord.com/invite/...`) strictly matching hosts.
pub fn is_discord_invite_url(input: &str) -> bool {
    let trimmed = input.trim();
    if !trimmed.contains('/') {
        return false;
    }
    extract_discord_invite_code(trimmed).is_some()
}

/// Checks whether a launched game name matches a comma-separated Discord trigger list.
pub fn matches_discord_trigger_game(game_name: &str, configured_csv: &str) -> bool {
    let g = game_name.trim().to_ascii_lowercase();
    if g.is_empty() || configured_csv.trim().is_empty() {
        return false;
    }
    configured_csv
        .split([',', ';'])
        .map(|s| s.trim().trim_end_matches(".exe").to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .any(|pat| g == pat || g.contains(&pat))
}

/// Opens a Discord voice/text channel URL via the OS protocol handler (preferring `discord://`).
pub fn open_discord_channel_url(url: &str) -> bool {
    let target = if let Some((g, c)) = parse_discord_channel_url(url) {
        format!("discord://-/channels/{g}/{c}")
    } else if url.trim().starts_with("https://discord.com/") || url.trim().starts_with("discord://") {
        url.trim().to_string()
    } else {
        return false;
    };
    let w_op = HSTRING::from("open");
    let w_url = HSTRING::from(target);
    let res = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(w_op.as_ptr()),
            PCWSTR(w_url.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
    (res.0 as isize) > 32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_discord_channel_urls_and_trigger_games() {
        assert_eq!(
            parse_discord_channel_url("https://discord.com/channels/123456/789012"),
            Some(("123456".into(), "789012".into()))
        );
        assert_eq!(
            parse_discord_channel_url("discord://-/channels/111/222?ref=1"),
            Some(("111".into(), "222".into()))
        );
        assert_eq!(parse_discord_channel_url("https://example.com/nope"), None);
        assert_eq!(parse_discord_channel_target("539698661303779338"), Some("539698661303779338".into()));
        assert_eq!(parse_discord_channel_target("https://discord.gg/abc123"), None);
        assert!(is_discord_invite_url("https://discord.gg/abc123"));
        assert!(is_discord_invite_url("https://discord.com/invite/xyz"));
        assert!(!is_discord_invite_url("https://evil.com/discord.gg/abc123"));
        assert!(!is_discord_invite_url("https://discord.com/channels/111/222"));
        assert!(parse_app_semver("app-1.0.999") < parse_app_semver("app-1.0.1000"));

        assert!(matches_discord_trigger_game("valorant-win64-shipping", "cs2.exe, valorant, dota2"));
        assert!(matches_discord_trigger_game("cs2", "cs2.exe, apex"));
        assert!(!matches_discord_trigger_game("notepad", "cs2.exe, valorant"));
    }
}
