//! 100% local, zero-latency contextual clipboard analyzer for the Smart Pill micro-banner.
//! Detects: `#hex` color, URLs with tracking params, JWT, compact JSON, Unix timestamps,
//! existing Windows paths, instant calculations, and natural-language questions for Quick Ask.

use crate::converter::evaluate_quick_query;
use crate::json::{parse_json, JsonValue};
use crate::theme::ColorRgba;

#[path = "smart_clip_fmt.rs"]
mod fmt;
#[path = "smart_clip_lang.rs"]
mod lang;

pub use fmt::format_unix_iso;
use fmt::{decode_b64url, pretty_print_json, rgb_to_hsl};

const MAX_ANALYZE_CHARS: usize = 12_000;

/// Action executed when the user clicks the Smart Pill micro-banner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SmartClipAction {
    CopyText(String),
    OpenPath(String),
    OpenUrl(String),
    SendToQuickAsk(String),
    TranslateToSpanish(String),
}

/// Ready-to-display Smart Pill suggestion returned in ~0 ms.
#[derive(Debug, Clone, PartialEq)]
pub struct SmartClipSuggestion {
    pub title: String,
    pub subtitle: String,
    pub action_label: String,
    pub action: SmartClipAction,
    pub accent: ColorRgba,
    pub swatch: Option<ColorRgba>,
}

/// Analyzes copied text locally. `path_probe(path)` returns `Some(true)` for a directory,
/// `Some(false)` for a file, or `None` if it does not exist.
pub fn analyze_clipboard_smart<F>(
    text: &str,
    now_unix_sec: i64,
    tz_offset_min: i32,
    path_probe: F,
) -> Option<SmartClipSuggestion>
where
    F: Fn(&str) -> Option<bool>,
{
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_ANALYZE_CHARS * 4 {
        return None;
    }
    if trimmed.chars().count() > MAX_ANALYZE_CHARS {
        return None;
    }

    if let Some(s) = detect_hex_color(trimmed) {
        return Some(s);
    }
    if let Some(s) = detect_rgb_color(trimmed) {
        return Some(s);
    }
    if let Some(s) = detect_url(trimmed) {
        return Some(s);
    }
    if let Some(s) = detect_email(trimmed) {
        return Some(s);
    }
    if let Some(s) = detect_jwt(trimmed, now_unix_sec, tz_offset_min) {
        return Some(s);
    }
    if let Some(s) = detect_compact_json(trimmed) {
        return Some(s);
    }
    if let Some(s) = detect_unix_timestamp(trimmed, tz_offset_min) {
        return Some(s);
    }
    if let Some(s) = detect_local_path(trimmed, &path_probe) {
        return Some(s);
    }
    if let Some(s) = detect_quick_calc_or_question(trimmed) {
        return Some(s);
    }
    lang::detect_non_spanish_text(trimmed)
}

fn detect_hex_color(s: &str) -> Option<SmartClipSuggestion> {
    if !s.starts_with('#') || s.contains(char::is_whitespace) {
        return None;
    }
    let hex = &s[1..];
    let (r, g, b, a) = match hex.len() {
        3 => {
            let n = u16::from_str_radix(hex, 16).ok()?;
            let r = ((n >> 8) & 0xF) as u8;
            let g = ((n >> 4) & 0xF) as u8;
            let b = (n & 0xF) as u8;
            (r * 17, g * 17, b * 17, 255u8)
        }
        6 => {
            let n = u32::from_str_radix(hex, 16).ok()?;
            (((n >> 16) & 0xFF) as u8, ((n >> 8) & 0xFF) as u8, (n & 0xFF) as u8, 255u8)
        }
        8 => {
            let n = u32::from_str_radix(hex, 16).ok()?;
            (
                ((n >> 24) & 0xFF) as u8,
                ((n >> 16) & 0xFF) as u8,
                ((n >> 8) & 0xFF) as u8,
                (n & 0xFF) as u8,
            )
        }
        _ => return None,
    };
    let (h, sat, l) = rgb_to_hsl(r, g, b);
    let rgb_str = if a < 255 {
        format!("rgba({r}, {g}, {b}, {:.2})", a as f32 / 255.0)
    } else {
        format!("rgb({r}, {g}, {b})")
    };
    let swatch = ColorRgba::new(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0);
    Some(SmartClipSuggestion {
        title: format!("Color {}", s.to_ascii_uppercase()),
        subtitle: format!("{rgb_str} · hsl({h}°, {sat}%, {l}%)"),
        action_label: String::from("Copiar RGB"),
        action: SmartClipAction::CopyText(rgb_str),
        accent: swatch,
        swatch: Some(swatch),
    })
}

fn is_tracker_param(key: &str, host_low: &str) -> bool {
    let k = key.to_ascii_lowercase();
    if k.starts_with("utm_") {
        return true;
    }
    if matches!(
        k.as_str(),
        "fbclid"
            | "gclid"
            | "msclkid"
            | "dclid"
            | "yclid"
            | "mc_cid"
            | "mc_eid"
            | "igshid"
            | "ref_src"
            | "ref_url"
            | "fb_action_ids"
            | "fb_source"
    ) {
        return true;
    }
    if k == "si"
        && (host_low.ends_with("youtube.com")
            || host_low == "youtu.be"
            || host_low.ends_with("youtu.be")
            || host_low == "open.spotify.com")
    {
        return true;
    }
    false
}

fn detect_rgb_color(s: &str) -> Option<SmartClipSuggestion> {
    let low = s.to_ascii_lowercase();
    let inner = low
        .strip_prefix("rgb(")
        .or_else(|| low.strip_prefix("rgba("))?
        .strip_suffix(')')?;
    let mut parts = inner.split(',').map(str::trim);
    let r: u8 = parts.next()?.parse().ok()?;
    let g: u8 = parts.next()?.parse().ok()?;
    let b: u8 = parts.next()?.parse().ok()?;
    let hex = format!("#{r:02X}{g:02X}{b:02X}");
    let (h, sat, l) = rgb_to_hsl(r, g, b);
    let swatch = ColorRgba::new(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0);
    Some(SmartClipSuggestion {
        title: format!("Color {hex}"),
        subtitle: format!("rgb({r}, {g}, {b}) · hsl({h}°, {sat}%, {l}%)"),
        action_label: String::from("Copiar HEX"),
        action: SmartClipAction::CopyText(hex),
        accent: swatch,
        swatch: Some(swatch),
    })
}

fn detect_email(s: &str) -> Option<SmartClipSuggestion> {
    if s.len() < 6 || s.len() > 160 || s.contains(char::is_whitespace) || s.contains('/') {
        return None;
    }
    let (local, domain) = s.split_once('@')?;
    if local.is_empty() || domain.contains('@') || !domain.contains('.') {
        return None;
    }
    let tld = domain.rsplit('.').next()?;
    if tld.len() < 2 || !tld.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    Some(SmartClipSuggestion {
        title: String::from("Correo detectado"),
        subtitle: s.to_string(),
        action_label: String::from("Abrir"),
        action: SmartClipAction::OpenUrl(format!("mailto:{s}")),
        accent: ColorRgba::from_hex(0x34D399, 1.0),
        swatch: None,
    })
}

fn detect_url(s: &str) -> Option<SmartClipSuggestion> {
    if s.contains(['\n', '\r', ' ', '\t']) {
        return None;
    }
    let low = s.to_ascii_lowercase();
    let normalized_storage;
    let (target_url, after_scheme) = if low.starts_with("https://") {
        (s, &s[8..])
    } else if low.starts_with("http://") {
        (s, &s[7..])
    } else if low.starts_with("www.") && s.len() > 7 {
        normalized_storage = format!("https://{s}");
        (normalized_storage.as_str(), s)
    } else {
        return None;
    };
    let host_end = after_scheme.find(['/', '?', '#']).unwrap_or(after_scheme.len());
    let host_low = after_scheme[..host_end].to_ascii_lowercase();
    if host_low.is_empty() || !host_low.contains('.') {
        return None;
    }

    if let Some(q_pos) = target_url.find('?') {
        let (before_hash, hash) = match target_url.find('#') {
            Some(h) if h > q_pos => (&target_url[..h], &target_url[h..]),
            _ => (target_url, ""),
        };
        let base = &before_hash[..q_pos];
        let query = &before_hash[q_pos + 1..];
        if !query.is_empty() {
            let mut kept = Vec::new();
            let mut removed = 0usize;
            for pair in query.split('&') {
                if pair.is_empty() {
                    continue;
                }
                let key = pair.split('=').next().unwrap_or(pair);
                if is_tracker_param(key, &host_low) {
                    removed += 1;
                } else {
                    kept.push(pair);
                }
            }
            if removed > 0 {
                let clean = if kept.is_empty() {
                    format!("{base}{hash}")
                } else {
                    format!("{base}?{}{hash}", kept.join("&"))
                };
                let label = if removed == 1 {
                    "1 rastreador eliminado".into()
                } else {
                    format!("{removed} rastreadores eliminados")
                };
                return Some(SmartClipSuggestion {
                    title: String::from("URL con rastreadores"),
                    subtitle: format!("{host_low} · {label}"),
                    action_label: String::from("Limpiar"),
                    action: SmartClipAction::CopyText(clean),
                    accent: ColorRgba::from_hex(0x38BDF8, 1.0),
                    swatch: None,
                });
            }
        }
    }

    Some(SmartClipSuggestion {
        title: String::from("Enlace detectado"),
        subtitle: host_low,
        action_label: String::from("Abrir"),
        action: SmartClipAction::OpenUrl(target_url.to_string()),
        accent: ColorRgba::from_hex(0x60A5FA, 1.0),
        swatch: None,
    })
}

fn detect_jwt(s: &str, now_unix_sec: i64, tz_offset_min: i32) -> Option<SmartClipSuggestion> {
    if s.contains(char::is_whitespace) {
        return None;
    }
    let mut parts = s.split('.');
    let h = parts.next()?;
    let p = parts.next()?;
    let _sig = parts.next()?;
    if parts.next().is_some() || !h.starts_with("eyJ") || !p.starts_with("eyJ") {
        return None;
    }
    let payload_bytes = decode_b64url(p)?;
    let payload_str = std::str::from_utf8(&payload_bytes).ok()?;
    let val = parse_json(payload_str)?;
    let mut summary = Vec::new();
    for key in ["sub", "email", "iss"] {
        if let Some(v) = val.get(key).and_then(JsonValue::as_str) {
            if !v.is_empty() {
                let short: String = v.chars().take(24).collect();
                summary.push(short);
                break;
            }
        }
    }
    if let Some(exp) = val.get("exp").and_then(JsonValue::as_i64) {
        if exp < now_unix_sec {
            summary.push(String::from("Expirado"));
        } else {
            let local = format_unix_iso(exp.saturating_add(tz_offset_min as i64 * 60));
            summary.push(format!("Exp {}", &local[..16]));
        }
    }
    let pretty = pretty_print_json(&val, 0);
    Some(SmartClipSuggestion {
        title: String::from("Token JWT detectado"),
        subtitle: if summary.is_empty() {
            String::from("Clic para copiar payload JSON")
        } else {
            summary.join(" · ")
        },
        action_label: String::from("Copiar JSON"),
        action: SmartClipAction::CopyText(pretty),
        accent: ColorRgba::from_hex(0xF59E0B, 1.0),
        swatch: None,
    })
}

fn detect_compact_json(s: &str) -> Option<SmartClipSuggestion> {
    if s.len() < 16 {
        return None;
    }
    let first = s.as_bytes()[0];
    let last = *s.as_bytes().last()?;
    if !((first == b'{' && last == b'}') || (first == b'[' && last == b']')) {
        return None;
    }
    let val = parse_json(s)?;
    let pretty = pretty_print_json(&val, 0);
    if pretty == s {
        return None;
    }
    let kind = match &val {
        JsonValue::Object(m) => format!("Objeto ({} claves)", m.len()),
        JsonValue::Array(a) => format!("Lista ({} elementos)", a.len()),
        _ => String::from("JSON válido"),
    };
    Some(SmartClipSuggestion {
        title: String::from("JSON compacto"),
        subtitle: format!("{kind} · Formatear con indentación"),
        action_label: String::from("Formatear"),
        action: SmartClipAction::CopyText(pretty),
        accent: ColorRgba::from_hex(0xA78BFA, 1.0),
        swatch: None,
    })
}

fn detect_unix_timestamp(s: &str, tz_offset_min: i32) -> Option<SmartClipSuggestion> {
    if !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (secs, unit) = match s.len() {
        10 => {
            let v: i64 = s.parse().ok()?;
            if !(1_000_000_000..=4_102_444_800).contains(&v) {
                return None;
            }
            (v, "s")
        }
        13 => {
            let v: i64 = s.parse().ok()?;
            if !(1_000_000_000_000..=4_102_444_800_000).contains(&v) {
                return None;
            }
            (v / 1000, "ms")
        }
        _ => return None,
    };
    let utc = format_unix_iso(secs);
    let local = format_unix_iso(secs.saturating_add(tz_offset_min as i64 * 60));
    Some(SmartClipSuggestion {
        title: format!("Timestamp ({unit}) · {local}"),
        subtitle: format!("UTC {utc}"),
        action_label: String::from("Copiar fecha"),
        action: SmartClipAction::CopyText(local),
        accent: ColorRgba::from_hex(0x34D399, 1.0),
        swatch: None,
    })
}

fn detect_local_path<F>(s: &str, path_probe: &F) -> Option<SmartClipSuggestion>
where
    F: Fn(&str) -> Option<bool>,
{
    if s.contains(['\n', '\r']) {
        return None;
    }
    let unquoted = s
        .strip_prefix('"')
        .and_then(|x| x.strip_suffix('"'))
        .unwrap_or(s)
        .trim();
    if unquoted.len() < 3 || unquoted.len() > 260 {
        return None;
    }
    let b = unquoted.as_bytes();
    let is_drive = b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\';
    let is_unc = unquoted.starts_with("\\\\") && unquoted.len() > 4;
    if !is_drive && !is_unc {
        return None;
    }
    let is_dir = path_probe(unquoted)?;
    let name = unquoted
        .rsplit('\\')
        .find(|seg| !seg.is_empty())
        .unwrap_or(unquoted);
    Some(SmartClipSuggestion {
        title: if is_dir {
            String::from("Carpeta local")
        } else {
            String::from("Archivo local")
        },
        subtitle: name.to_string(),
        action_label: String::from("Abrir"),
        action: SmartClipAction::OpenPath(unquoted.to_string()),
        accent: ColorRgba::from_hex(0x60A5FA, 1.0),
        swatch: None,
    })
}

fn detect_quick_calc_or_question(s: &str) -> Option<SmartClipSuggestion> {
    if !s.contains(['\n', '\r']) {
        if let Some(calc) = evaluate_quick_query(s) {
            return Some(SmartClipSuggestion {
                title: calc.headline,
                subtitle: calc.detail,
                action_label: String::from("Copiar"),
                action: SmartClipAction::CopyText(calc.copy_value),
                accent: ColorRgba::from_hex(0x818CF8, 1.0),
                swatch: None,
            });
        }
    }
    let len = s.chars().count();
    if (12..=280).contains(&len) && s.ends_with('?') && s.split_whitespace().count() >= 3 {
        let collapsed: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
        let mut preview: String = collapsed.chars().take(44).collect();
        if collapsed.chars().count() > 44 {
            preview.push('…');
        }
        return Some(SmartClipSuggestion {
            title: String::from("Preguntar en Quick Ask"),
            subtitle: preview,
            action_label: String::from("Quick Ask"),
            action: SmartClipAction::SendToQuickAsk(s.to_string()),
            accent: ColorRgba::from_hex(0x818CF8, 1.0),
            swatch: None,
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_path(_: &str) -> Option<bool> {
        None
    }

    #[test]
    fn detects_hex_color_with_swatch() {
        let s = analyze_clipboard_smart("#3B82F6", 1_700_000_000, -360, no_path).expect("hex");
        assert!(s.swatch.is_some());
        assert_eq!(s.action, SmartClipAction::CopyText("rgb(59, 130, 246)".into()));
        assert!(s.subtitle.contains("hsl("));
    }

    #[test]
    fn strips_url_trackers_and_opens_clean_urls() {
        let url = "https://youtu.be/abc123?si=xyz&utm_source=share&t=42";
        let s = analyze_clipboard_smart(url, 1_700_000_000, 0, no_path).expect("url");
        assert_eq!(s.action, SmartClipAction::CopyText("https://youtu.be/abc123?t=42".into()));
        let clean = analyze_clipboard_smart("https://campus.uveg.edu.mx/auth", 1_700_000_000, 0, no_path)
            .expect("clean url");
        assert_eq!(clean.title, "Enlace detectado");
        assert_eq!(clean.action, SmartClipAction::OpenUrl("https://campus.uveg.edu.mx/auth".into()));

        let www = analyze_clipboard_smart("www.github.com/rust-lang/rust", 1_700_000_000, 0, no_path)
            .expect("www url");
        assert_eq!(www.action, SmartClipAction::OpenUrl("https://www.github.com/rust-lang/rust".into()));
    }

    #[test]
    fn detects_rgb_color_and_email() {
        let c = analyze_clipboard_smart("rgb(59, 130, 246)", 0, 0, no_path).expect("rgb");
        assert_eq!(c.action, SmartClipAction::CopyText("#3B82F6".into()));
        assert!(c.swatch.is_some());
        let em = analyze_clipboard_smart("usuario@ejemplo.com", 0, 0, no_path).expect("email");
        assert_eq!(em.action, SmartClipAction::OpenUrl("mailto:usuario@ejemplo.com".into()));
    }

    #[test]
    fn detects_jwt_and_compact_json() {
        // {"sub":"alice","exp":1700003600}
        let jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJhbGljZSIsImV4cCI6MTcwMDAwMzYwMH0.sig";
        let s = analyze_clipboard_smart(jwt, 1_700_000_000, 0, no_path).expect("jwt");
        assert_eq!(s.action_label, "Copiar JSON");
        assert!(s.subtitle.contains("alice"));

        let j = r#"{"name":"ailand","version":5}"#;
        let sj = analyze_clipboard_smart(j, 1_700_000_000, 0, no_path).expect("json");
        assert_eq!(sj.action_label, "Formatear");
        if let SmartClipAction::CopyText(out) = sj.action {
            assert!(out.contains("\n  \"name\""));
        } else {
            panic!("expected CopyText");
        }
    }

    #[test]
    fn converts_unix_timestamp_and_probes_path() {
        let s = analyze_clipboard_smart("1700000000", 1_700_000_000, 0, no_path).expect("ts");
        assert!(s.title.contains("2023-11-14 22:13:20"));
        assert!(analyze_clipboard_smart("12345", 1_700_000_000, 0, no_path).is_none());

        let sp = analyze_clipboard_smart(r#""C:\Users\test\notes.txt""#, 0, 0, |p| {
            (p == r"C:\Users\test\notes.txt").then_some(false)
        })
        .expect("path");
        assert_eq!(sp.action, SmartClipAction::OpenPath(r"C:\Users\test\notes.txt".into()));
    }

    #[test]
    fn detects_question_for_quick_ask_and_ignores_plain_text() {
        let q = analyze_clipboard_smart("¿Cómo funciona el borrow checker en Rust?", 0, 0, no_path)
            .expect("question");
        assert!(matches!(q.action, SmartClipAction::SendToQuickAsk(_)));
        assert!(analyze_clipboard_smart("nota rápida sin formato", 0, 0, no_path).is_none());
    }
}
