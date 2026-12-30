//! Gemini SSE streaming protocol helpers and line decoder.

use ailand_core::parse_json;

/// Extracts non-thought text from a single Gemini SSE JSON object (`candidates[0].content.parts`).
pub fn extract_gemini_sse_text(json: &str) -> Option<String> {
    let root = parse_json(json)?;
    let parts = root
        .get("candidates")?
        .as_array()?
        .first()?
        .get("content")?
        .get("parts")?
        .as_array()?;
    let mut out = String::new();
    for part in parts {
        if part.get("thought").and_then(|v| v.as_bool()) == Some(true) {
            continue;
        }
        if let Some(text) = part.get("text").and_then(|v| v.as_str()) {
            if !text.is_empty() {
                out.push_str(text);
            }
        }
    }
    (!out.is_empty()).then_some(out)
}

/// Drains every complete `\n`-terminated line from `raw_buf` and decodes UTF-8 lossily so
/// multi-byte characters split across `WinHttpReadData` chunks are never dropped.
pub(super) fn drain_complete_sse_lines(raw_buf: &mut Vec<u8>) -> Vec<String> {
    let mut lines = Vec::new();
    while let Some(pos) = raw_buf.iter().position(|&b| b == b'\n') {
        let mut line_bytes: Vec<u8> = raw_buf.drain(..=pos).collect();
        while matches!(line_bytes.last(), Some(b'\n' | b'\r')) {
            line_bytes.pop();
        }
        lines.push(String::from_utf8_lossy(&line_bytes).into_owned());
    }
    lines
}

pub(super) fn handle_sse_line(
    line: &str,
    emitted: &mut bool,
    on_chunk: &mut impl FnMut(String),
) -> bool {
    let Some(json) = line.trim().strip_prefix("data:") else {
        return false;
    };
    let json = json.trim();
    if json == "[DONE]" {
        return true;
    }
    if let Some(piece) = extract_gemini_sse_text(json) {
        *emitted = true;
        on_chunk(piece);
    }
    false
}

pub(super) fn extract_api_error_message(raw_body: &str) -> Option<String> {
    let root = parse_json(raw_body.trim())?;
    let msg = root.get("error")?.get("message")?.as_str()?.trim();
    if msg.is_empty() {
        return None;
    }
    Some(msg.chars().take(180).collect())
}

pub(super) fn format_http_error(status_code: u32, raw_body: &str, api_key: &str) -> String {
    let detail = extract_api_error_message(raw_body)
        .map(|m| if !api_key.is_empty() { m.replace(api_key, "***") } else { m });
    match status_code {
        401 | 403 => match detail {
            Some(d) => format!("API Key inválida o sin permisos ({d})"),
            None => "API Key de Gemini inválida o sin permisos (HTTP 401/403)".into(),
        },
        404 => match detail {
            Some(d) => format!("Modelo no disponible (HTTP 404): {d}"),
            None => "Modelo Gemini no disponible (HTTP 404)".into(),
        },
        429 => match detail {
            Some(d) => format!("Cuota temporal alcanzada (HTTP 429): {d}"),
            None => "Cuota temporal de Gemini alcanzada (HTTP 429)".into(),
        },
        c => match detail {
            Some(d) => format!("Gemini HTTP {c}: {d}"),
            None => format!("Error de Gemini API (HTTP {c})"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_gemini_sse_text_and_skips_thought_parts() {
        let normal = r#"{"candidates":[{"content":{"parts":[{"text":"Hola "},{"text":"m\u00e9xico"}],"role":"model"}}]}"#;
        assert_eq!(extract_gemini_sse_text(normal), Some("Hola méxico".into()));

        let with_thought = r#"{"candidates":[{"content":{"parts":[{"text":"razonamiento","thought":true},{"text":"OK"}],"role":"model"}}]}"#;
        assert_eq!(extract_gemini_sse_text(with_thought), Some("OK".into()));

        let sig_only = r#"{"candidates":[{"content":{"parts":[{"text":"","thoughtSignature":"EqQB"}],"role":"model"}}]}"#;
        assert_eq!(extract_gemini_sse_text(sig_only), None);
    }

    #[test]
    fn drains_utf8_lines_split_across_chunks() {
        let full = "data: café\r\ndata: fin\n".as_bytes();
        let split = full.iter().position(|&b| b == 0xC3).unwrap() + 1;
        let mut raw = Vec::new();
        raw.extend_from_slice(&full[..split]);
        assert!(drain_complete_sse_lines(&mut raw).is_empty());
        raw.extend_from_slice(&full[split..]);
        let lines = drain_complete_sse_lines(&mut raw);
        assert_eq!(lines, vec!["data: café", "data: fin"]);
        assert!(raw.is_empty());
    }

    #[test]
    fn formats_and_redacts_api_error_body() {
        let body = r#"{"error":{"code":403,"message":"Invalid key abc123SECRET"}}"#;
        let msg = format_http_error(403, body, "abc123SECRET");
        assert!(msg.contains("Invalid key ***"));
        assert!(!msg.contains("abc123SECRET"));
    }
}
