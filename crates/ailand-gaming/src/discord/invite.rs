//! Discord public invite metadata resolver via Windows `winhttp.dll`.
//! Zero redirects allowed, strict 32 KB response cap, 4 s timeout, RAII handles.

use std::ffi::c_void;
use std::ptr;

use ailand_core::parse_json;
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetOption,
    WinHttpSetTimeouts, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_OPTION_REDIRECT_POLICY, WINHTTP_OPTION_REDIRECT_POLICY_NEVER,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
};

const DISCORD_HOST: &str = "discord.com";
const MAX_INVITE_BYTES: usize = 32 * 1024;

struct WinHttpHandle(*mut c_void);

impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
            self.0 = ptr::null_mut();
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedDiscordInvite {
    pub guild_id: String,
    pub guild_name: String,
    pub voice_channel_id: Option<String>,
    pub voice_channel_name: Option<String>,
}

/// Extracts an invite code from strict `discord.gg/CODE`, `discord.com/invite/CODE`,
/// `discordapp.com/invite/CODE` URLs (no spoofed hosts or userinfo) or a bare valid code.
pub fn extract_discord_invite_code(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.bytes().any(|b| b <= 0x20 || b == 0x7F) {
        return None;
    }
    let code_part = if trimmed.contains("://")
        || trimmed.to_ascii_lowercase().starts_with("discord.gg/")
        || trimmed.to_ascii_lowercase().starts_with("www.discord.gg/")
        || trimmed.to_ascii_lowercase().starts_with("discord.com/")
        || trimmed.to_ascii_lowercase().starts_with("www.discord.com/")
        || trimmed.to_ascii_lowercase().starts_with("ptb.discord.com/")
        || trimmed.to_ascii_lowercase().starts_with("canary.discord.com/")
        || trimmed.to_ascii_lowercase().starts_with("discordapp.com/")
        || trimmed.to_ascii_lowercase().starts_with("www.discordapp.com/")
    {
        let without_scheme = if let Some(rest) = trimmed.strip_prefix("https://") {
            rest
        } else if let Some(rest) = trimmed.strip_prefix("http://") {
            rest
        } else if trimmed.contains("://") {
            return None;
        } else {
            trimmed
        };
        let (host_raw, path_raw) = without_scheme.split_once('/')?;
        if host_raw.contains('@') || host_raw.contains('\\') {
            return None;
        }
        let host = host_raw.to_ascii_lowercase();
        let path = path_raw.split(['?', '#']).next().unwrap_or("");
        let rest_path = if matches!(host.as_str(), "discord.gg" | "www.discord.gg") {
            path
        } else if matches!(
            host.as_str(),
            "discord.com"
                | "www.discord.com"
                | "ptb.discord.com"
                | "canary.discord.com"
                | "discordapp.com"
                | "www.discordapp.com"
        ) {
            path.strip_prefix("invite/")?
        } else {
            return None;
        };
        let seg = rest_path.trim_end_matches('/');
        if seg.contains('/') {
            return None;
        }
        seg
    } else if !trimmed.contains(['/', ':', '?', '#', ' ', '@', '\\']) {
        trimmed
    } else {
        return None;
    };

    let clean = code_part.trim();
    if !(2..=64).contains(&clean.len()) {
        return None;
    }
    let valid_chars = clean
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
    let has_alnum = clean.bytes().any(|b| b.is_ascii_alphanumeric());
    (valid_chars && has_alnum).then(|| clean.to_string())
}

fn is_valid_snowflake(s: &str) -> bool {
    (15..=22).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())
}

fn sanitize_label(raw: &str, fallback: &str) -> String {
    let clean: String = raw
        .chars()
        .filter(|c| !c.is_control())
        .take(128)
        .collect();
    let trimmed = clean.trim();
    if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed.to_string()
    }
}

/// Parses the JSON payload from `GET /api/v10/invites/{code}`.
/// Validates numeric snowflakes and only populates `voice_channel_id` for Voice (`2`) / Stage (`13`).
pub fn parse_invite_json(body: &str) -> Option<ResolvedDiscordInvite> {
    let val = parse_json(body)?;
    let guild = val.get("guild")?;
    let guild_id = guild
        .get("id")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if !is_valid_snowflake(&guild_id) {
        return None;
    }
    let guild_name = sanitize_label(
        guild.get("name").and_then(|v| v.as_str()).unwrap_or("Servidor"),
        "Servidor",
    );

    let (voice_channel_id, voice_channel_name) = match val.get("channel") {
        Some(ch) => {
            let ctype = ch.get("type").and_then(|v| v.as_i64()).unwrap_or(-1);
            if matches!(ctype, 2 | 13) {
                let cid = ch
                    .get("id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let cname = sanitize_label(
                    ch.get("name").and_then(|v| v.as_str()).unwrap_or("Voz"),
                    "Voz",
                );
                if is_valid_snowflake(&cid) {
                    (Some(cid), Some(cname))
                } else {
                    (None, None)
                }
            } else {
                (None, None)
            }
        }
        None => (None, None),
    };

    Some(ResolvedDiscordInvite {
        guild_id,
        guild_name,
        voice_channel_id,
        voice_channel_name,
    })
}

/// Resolves a Discord invite URL or code via the public Discord API.
pub fn resolve_discord_invite(url_or_code: &str) -> Option<ResolvedDiscordInvite> {
    let code = extract_discord_invite_code(url_or_code)?;
    let agent = HSTRING::from("AilandNative/5.0 (Windows)");
    let host = HSTRING::from(DISCORD_HOST);
    let verb = HSTRING::from("GET");
    let path = HSTRING::from(format!("/api/v10/invites/{code}"));

    unsafe {
        let session = WinHttpHandle(WinHttpOpen(
            PCWSTR(agent.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ));
        if session.0.is_null() {
            return None;
        }
        let _ = WinHttpSetTimeouts(session.0, 4000, 4000, 4000, 4000);
        let connect = WinHttpHandle(WinHttpConnect(session.0, PCWSTR(host.as_ptr()), 443, 0));
        if connect.0.is_null() {
            return None;
        }
        let req = WinHttpHandle(WinHttpOpenRequest(
            connect.0,
            PCWSTR(verb.as_ptr()),
            PCWSTR(path.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            ptr::null(),
            WINHTTP_FLAG_SECURE,
        ));
        if req.0.is_null() {
            return None;
        }
        let policy: u32 = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
        let _ = WinHttpSetOption(
            Some(req.0),
            WINHTTP_OPTION_REDIRECT_POLICY,
            Some(std::slice::from_raw_parts((&policy as *const u32).cast::<u8>(), 4)),
        );

        let sent = WinHttpSendRequest(req.0, None, None, 0, 0, 0).is_ok()
            && WinHttpReceiveResponse(req.0, ptr::null_mut()).is_ok();
        if !sent {
            return None;
        }

        let mut status_code = 0u32;
        let mut status_sz = 4u32;
        if WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status_code as *mut u32).cast()),
            &mut status_sz,
            ptr::null_mut(),
        )
        .is_err()
        {
            return None;
        }
        if !(200..300).contains(&status_code) {
            return None;
        }

        let mut out = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            let mut read = 0u32;
            if WinHttpReadData(req.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut read).is_err()
            {
                return None;
            }
            if read == 0 {
                break;
            }
            let next_len = out.len().checked_add(read as usize)?;
            if next_len > MAX_INVITE_BYTES {
                return None;
            }
            out.extend_from_slice(&buf[..read as usize]);
        }

        let text = std::str::from_utf8(&out).ok()?;
        parse_invite_json(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_discord_invite_codes() {
        assert_eq!(
            extract_discord_invite_code("https://discord.gg/XmfCky5ch"),
            Some("XmfCky5ch".into())
        );
        assert_eq!(
            extract_discord_invite_code("https://discord.com/invite/AbC-123_xy?event=9#top"),
            Some("AbC-123_xy".into())
        );
        assert_eq!(
            extract_discord_invite_code("https://discordapp.com/invite/test99/"),
            Some("test99".into())
        );
        assert_eq!(extract_discord_invite_code("XmfCky5ch"), Some("XmfCky5ch".into()));
        assert_eq!(extract_discord_invite_code("https://example.com/invite/nope"), None);
        assert_eq!(extract_discord_invite_code("https://evil.com/discord.gg/abc"), None);
        assert_eq!(extract_discord_invite_code("https://notdiscord.gg/abc"), None);
        assert_eq!(extract_discord_invite_code("https://discord.gg@evil.com/abc"), None);
        assert_eq!(extract_discord_invite_code("javascript:discord.gg/abc"), None);
        assert_eq!(extract_discord_invite_code("abc?evil=1"), None);
        assert_eq!(extract_discord_invite_code("a"), None);
        assert_eq!(extract_discord_invite_code("---"), None);
        assert_eq!(extract_discord_invite_code("https://discord.gg/bad code!"), None);
    }

    #[test]
    fn parses_text_and_voice_invite_json() {
        let text_inv = r#"{
            "guild": {"id": "539698660867309569", "name": "Pordos"},
            "channel": {"id": "539698661303779334", "name": "general", "type": 0}
        }"#;
        let r_text = parse_invite_json(text_inv).expect("text invite");
        assert_eq!(r_text.guild_id, "539698660867309569");
        assert_eq!(r_text.guild_name, "Pordos");
        assert_eq!(r_text.voice_channel_id, None);
        assert_eq!(r_text.voice_channel_name, None);

        let voice_inv = r#"{
            "guild": {"id": "111222333444555666", "name": "Squad\u0007"},
            "channel": {"id": "222333444555666777", "name": "CS2", "type": 2}
        }"#;
        let r_voice = parse_invite_json(voice_inv).expect("voice invite");
        assert_eq!(r_voice.guild_id, "111222333444555666");
        assert_eq!(r_voice.guild_name, "Squad");
        assert_eq!(r_voice.voice_channel_id.as_deref(), Some("222333444555666777"));
        assert_eq!(r_voice.voice_channel_name.as_deref(), Some("CS2"));

        let bad_sf = r#"{"guild":{"id":"111","name":"TooShort"}}"#;
        assert!(parse_invite_json(bad_sf).is_none());
    }
}
