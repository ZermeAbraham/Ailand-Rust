//! Pure Rust parsers for Smooth `config.toml` (read-only), `ailand-guard` IPC state JSON,
//! and Windows `wpndatabase.db` toast XML payloads (zero OS dependencies).

use crate::json::parse_json;
use crate::theme::ColorRgba;

/// Read-only snapshot extracted from `%LOCALAPPDATA%\Smooth\config.toml`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SmoothConfigSnapshot {
    pub accent: Option<ColorRgba>,
    pub bar_edge: String,
}

fn parse_hex_rgb(raw: &str) -> Option<ColorRgba> {
    let hex = raw.trim().trim_start_matches('#');
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let v = u32::from_str_radix(hex, 16).ok()?;
    Some(ColorRgba::from_hex(v, 1.0))
}

fn unquote_toml_str(val: &str) -> &str {
    let t = val.trim();
    if let Some(s) = t.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        s
    } else if let Some(s) = t.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
        s
    } else {
        t
    }
}

fn strip_toml_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut in_double = false;
    let mut in_single = false;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if in_double {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_double = false;
            }
        } else if in_single {
            if b == b'\'' {
                in_single = false;
            }
        } else {
            match b {
                b'"' => in_double = true,
                b'\'' => in_single = true,
                b'#' => return line[..i].trim(),
                _ => {}
            }
        }
        i += 1;
    }
    line.trim()
}

/// Parses `[look] accent` and `[bar] edge` from Smooth's `config.toml` without external crates.
pub fn parse_smooth_config_toml(raw: &str) -> SmoothConfigSnapshot {
    let mut snap = SmoothConfigSnapshot::default();
    let mut section = "";
    for line in raw.lines() {
        let trimmed = strip_toml_comment(line);
        if trimmed.is_empty() {
            continue;
        }
        if let Some(sec) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            section = sec.trim();
            continue;
        }
        let Some((k, v_raw)) = trimmed.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = unquote_toml_str(v_raw);
        match (section, key) {
            ("look", "accent") => snap.accent = parse_hex_rgb(val),
            ("bar", "edge") => snap.bar_edge = val.to_ascii_lowercase(),
            _ => {}
        }
    }
    snap
}

/// Event types emitted by the standalone `ailand-guard.exe` companion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuardEventKind {
    GameLaunch,
    GameExit,
    SmoothState,
    GuardHeartbeat,
    RamAlert,
}

/// Parsed payload from `%LOCALAPPDATA%\AilandGuard\state.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuardStatePayload {
    pub seq: u64,
    pub pid: u32,
    pub boot_id: u64,
    pub timestamp_ms: u64,
    pub event: GuardEventKind,
    pub exe: String,
    pub smooth_running: bool,
    pub smooth_closed_by_guard: bool,
    pub in_game: bool,
    pub discord_hook: Option<bool>,
    pub ram_pct: Option<u8>,
    pub suggest_exe: String,
    pub suggest_ram_mb: u64,
}

/// Normalizes a game executable or tracker stem so `"cs2"` and `"cs2.exe"` match identically.
pub fn normalize_game_key(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    lower.strip_suffix(".exe").unwrap_or(&lower).to_string()
}

/// Parses `state.json` written atomically by `ailand-guard`.
pub fn parse_guard_state_json(raw: &str) -> Option<GuardStatePayload> {
    let v = parse_json(raw)?;
    let seq = v.get("seq").and_then(|x| x.as_i64()).unwrap_or(0).max(0) as u64;
    let pid = v.get("pid").and_then(|x| x.as_i64()).unwrap_or(0).max(0) as u32;
    let boot_id = v.get("boot_id").and_then(|x| x.as_i64()).unwrap_or(0).max(0) as u64;
    let timestamp_ms = v.get("timestamp_ms").and_then(|x| x.as_i64()).unwrap_or(0).max(0) as u64;
    let ev_str = v
        .get("event")
        .and_then(|x| x.as_str())
        .unwrap_or("heartbeat")
        .trim()
        .to_ascii_lowercase();
    let event = match ev_str.as_str() {
        "game_launch" | "launch" | "on_launch_hook" => GuardEventKind::GameLaunch,
        "game_exit" | "exit" | "on_exit_hook" => GuardEventKind::GameExit,
        "smooth_state" | "smooth" => GuardEventKind::SmoothState,
        "ram_alert" => GuardEventKind::RamAlert,
        _ => GuardEventKind::GuardHeartbeat,
    };
    let exe = v
        .get("exe")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let smooth_running = v
        .get("smooth_running")
        .and_then(|x| x.as_bool())
        .unwrap_or(false);
    let smooth_closed_by_guard = v
        .get("smooth_closed_by_guard")
        .and_then(|x| x.as_bool())
        .unwrap_or(false);
    let in_game = v.get("in_game").and_then(|x| x.as_bool()).unwrap_or(false);
    let discord_hook = v.get("discord_hook").and_then(|x| x.as_bool());
    let ram_pct = v.get("ram_pct").and_then(|x| x.as_i64()).map(|n| n.clamp(0, 100) as u8);
    let suggest_exe = v.get("suggest_exe").and_then(|x| x.as_str()).unwrap_or("").to_string();
    let suggest_ram_mb = v.get("suggest_ram_mb").and_then(|x| x.as_i64()).unwrap_or(0).max(0) as u64;
    Some(GuardStatePayload {
        seq,
        pid,
        boot_id,
        timestamp_ms,
        event,
        exe,
        smooth_running,
        smooth_closed_by_guard,
        in_game,
        discord_hook,
        ram_pct,
        suggest_exe,
        suggest_ram_mb,
    })
}

fn decode_xml_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let limit = after.len().min(12);
        let mut semi_pos = None;
        for (idx, b) in after.as_bytes()[..limit].iter().enumerate() {
            if *b == b';' {
                semi_pos = Some(idx);
                break;
            }
            if matches!(*b, b'&' | b'<' | b' ' | b'\t' | b'\r' | b'\n') {
                break;
            }
        }
        if let Some(semi) = semi_pos {
            let ent = &after[..semi];
            let decoded = match ent {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ if ent.starts_with("#x") || ent.starts_with("#X") => {
                    u32::from_str_radix(&ent[2..], 16).ok().and_then(char::from_u32)
                }
                _ if ent.starts_with('#') => ent[1..].parse::<u32>().ok().and_then(char::from_u32),
                _ => None,
            };
            if let Some(ch) = decoded {
                out.push(ch);
                rest = &after[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after;
    }
    out.push_str(rest);
    out
}

fn substitute_template_values(text: &str, data_values: &[(String, String)]) -> String {
    if data_values.is_empty() || !text.contains('{') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        if let Some(close) = after.find('}') {
            let key = &after[..close];
            if let Some((_, val)) = data_values.iter().find(|(k, _)| k == key) {
                out.push_str(val);
                rest = &after[close + 1..];
                continue;
            }
        }
        out.push('{');
        rest = after;
    }
    out.push_str(rest);
    out
}

fn find_tag_end(s: &str) -> Option<usize> {
    let mut quote: Option<u8> = None;
    for (i, b) in s.bytes().enumerate() {
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
        } else if b == b'"' || b == b'\'' {
            quote = Some(b);
        } else if b == b'>' {
            return Some(i);
        }
    }
    None
}

/// Extracts `(title, body)` from a Windows `wpndatabase.db` toast XML payload,
/// unescaping XML entities and substituting `{key}` placeholders from `NotificationData`.
pub fn extract_wpn_toast_texts(xml: &str, data_values: &[(String, String)]) -> (String, String) {
    let mut lines: Vec<String> = Vec::new();
    let mut cursor = xml;
    while let Some(start) = cursor.find("<text") {
        let tag_tail = &cursor[start + 5..];
        // Ensure `<text>` or `<text ...>`, not `<textbox>` or similar.
        if !tag_tail
            .as_bytes()
            .first()
            .is_some_and(|b| matches!(*b, b'>' | b' ' | b'\t' | b'\r' | b'\n' | b'/'))
        {
            cursor = tag_tail;
            continue;
        }
        let Some(gt) = find_tag_end(tag_tail) else {
            break;
        };
        if gt > 0 && tag_tail.as_bytes()[gt - 1] == b'/' {
            cursor = &tag_tail[gt + 1..];
            continue;
        }
        let content_start = &tag_tail[gt + 1..];
        let Some(end) = content_start.find("</text>") else {
            break;
        };
        let raw_inner = &content_start[..end];
        let unescaped = decode_xml_entities(raw_inner);
        let resolved = substitute_template_values(&unescaped, data_values);
        let trimmed = resolved.trim();
        if !trimmed.is_empty() && lines.last().map(String::as_str) != Some(trimmed) {
            lines.push(trimmed.to_string());
        }
        cursor = &content_start[end + 7..];
    }
    if lines.is_empty() {
        return (String::new(), String::new());
    }
    let title = lines.remove(0);
    let body = lines.join(" · ");
    (title, body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_smooth_config_accent_and_edge() {
        let raw = r##"
[general]
language = "auto"

[look]
theme = "auto"
accent = "#fb7185"

[bar]
edge = "bottom"
"##;
        let snap = parse_smooth_config_toml(raw);
        assert_eq!(snap.bar_edge, "bottom");
        let c = snap.accent.expect("accent color");
        assert_eq!((c.r * 255.0).round() as u8, 0xfb);
        assert_eq!((c.g * 255.0).round() as u8, 0x71);
        assert_eq!((c.b * 255.0).round() as u8, 0x85);
    }

    #[test]
    fn parses_guard_state_json_variants() {
        let raw = r#"{"seq":42,"pid":1234,"boot_id":777,"timestamp_ms":1700000000123,"event":"game_launch","exe":"cs2.exe","smooth_running":false,"smooth_closed_by_guard":true,"in_game":true,"discord_hook":false}"#;
        let st = parse_guard_state_json(raw).expect("valid guard json");
        assert_eq!(st.seq, 42);
        assert_eq!(st.pid, 1234);
        assert_eq!(st.boot_id, 777);
        assert_eq!(st.timestamp_ms, 1_700_000_000_123);
        assert_eq!(st.event, GuardEventKind::GameLaunch);
        assert_eq!(st.exe, "cs2.exe");
        assert!(!st.smooth_running);
        assert!(st.smooth_closed_by_guard);
        assert!(st.in_game);
        assert_eq!(st.discord_hook, Some(false));
        assert_eq!(normalize_game_key("CS2.EXE"), "cs2");
        assert_eq!(normalize_game_key("cs2"), "cs2");

        let ram_raw = r#"{"seq":43,"pid":1234,"boot_id":777,"timestamp_ms":1700000000200,"event":"ram_alert","exe":"cs2.exe","in_game":true,"ram_pct":89,"suggest_exe":"chrome.exe","suggest_ram_mb":1420}"#;
        let rs = parse_guard_state_json(ram_raw).expect("valid ram_alert json");
        assert_eq!(rs.event, GuardEventKind::RamAlert);
        assert_eq!(rs.ram_pct, Some(89));
        assert_eq!(rs.suggest_exe, "chrome.exe");
        assert_eq!(rs.suggest_ram_mb, 1420);
    }

    #[test]
    fn extracts_wpn_toast_texts_with_entities_and_bindings() {
        let xml = r#"<toast><visual><binding template="ToastGeneric"><text id="1">Banco &amp; Co</text><text id="2">Tu código es {otp} &lt;privado&gt;</text></binding></visual></toast>"#;
        let vals = vec![("otp".to_string(), "482910".to_string())];
        let (title, body) = extract_wpn_toast_texts(xml, &vals);
        assert_eq!(title, "Banco & Co");
        assert_eq!(body, "Tu código es 482910 <privado>");

        let quoted_toml = "[look] # inline\naccent = \"#fb7185\" # pink\n[bar]\nedge = \"bottom\" # trailing\n";
        let snap = parse_smooth_config_toml(quoted_toml);
        assert_eq!(snap.bar_edge, "bottom");
        assert!(snap.accent.is_some());

        let attr_xml = r#"<toast><text hint="a>b">Hola {a}</text></toast>"#;
        let (t2, _) = extract_wpn_toast_texts(attr_xml, &[("a".into(), "{b}".into()), ("b".into(), "X".into())]);
        assert_eq!(t2, "Hola {b}");
    }
}
