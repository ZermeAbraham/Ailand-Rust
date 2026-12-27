//! Lazy Discord Local RPC helpers (`\\.\pipe\discord-ipc-0..9`), channel URL parsing,
//! and game trigger matching. Zero threads and 0 MB RAM when idle.

pub mod ipc;

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

pub use ipc::DiscordIpcClient;

const GENERIC_RW: u32 = 0xC000_0000;

/// Probes whether a local Discord desktop client IPC pipe is currently open.
pub fn is_discord_ipc_available() -> bool {
    for idx in 0..10 {
        let pipe = HSTRING::from(format!(r"\\.\pipe\discord-ipc-{idx}"));
        unsafe {
            if let Ok(h) = CreateFileW(
                PCWSTR(pipe.as_ptr()),
                GENERIC_RW,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                None,
            ) {
                if h != INVALID_HANDLE_VALUE {
                    let _ = CloseHandle(h);
                    return true;
                }
            }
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

        assert!(matches_discord_trigger_game("valorant-win64-shipping", "cs2.exe, valorant, dota2"));
        assert!(matches_discord_trigger_game("cs2", "cs2.exe, apex"));
        assert!(!matches_discord_trigger_game("notepad", "cs2.exe, valorant"));
    }
}
