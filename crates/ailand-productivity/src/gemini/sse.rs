//! Gemini SSE streaming protocol helpers, multiline event framing, and error/safety decoder.

use ailand_core::parse_json;

pub(super) enum SseEventOutcome {
    Continue,
    Done,
    Error(String),
}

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

/// Detects in-stream Gemini API errors, `promptFeedback.blockReason`, or safety finish reasons.
pub(super) fn extract_stream_error_or_block(json: &str) -> Option<String> {
    let root = parse_json(json.trim())?;
    if let Some(msg) = root
        .get("error")
        .and_then(|e| e.get("message"))
        .and_then(|m| m.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let short: String = msg.chars().take(180).collect();
        return Some(format!("Gemini error: {short}"));
    }
    if let Some(reason) = root
        .get("promptFeedback")
        .and_then(|pf| pf.get("blockReason"))
        .and_then(|r| r.as_str())
        .filter(|s| !s.is_empty())
    {
        return Some(format!("Consulta bloqueada por seguridad ({reason})"));
    }
    if let Some(finish) = root
        .get("candidates")
        .and_then(|c| c.as_array())
        .and_then(|arr| arr.first())
        .and_then(|c| c.get("finishReason"))
        .and_then(|f| f.as_str())
    {
        match finish {
            "SAFETY" => return Some("Respuesta detenida por filtros de seguridad".into()),
            "RECITATION" => return Some("Respuesta detenida por posible recitación".into()),
            "PROHIBITED_CONTENT" => return Some("Contenido prohibido por las políticas de Gemini".into()),
            _ => {}
        }
    }
    None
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

/// Accumulates SSE `data:` lines into `event_data` and dispatches the complete JSON payload on
/// a blank line (per W3C SSE spec).
pub(super) fn feed_sse_line(
    line: &str,
    event_data: &mut String,
    emitted: &mut bool,
    on_chunk: &mut impl FnMut(String),
) -> SseEventOutcome {
    if line.is_empty() {
        return flush_sse_event(event_data, emitted, on_chunk);
    }
    if line.starts_with(':') {
        return SseEventOutcome::Continue;
    }
    if let Some(rest) = line.strip_prefix("data:") {
        let piece = rest.strip_prefix(' ').unwrap_or(rest);
        if !event_data.is_empty() {
            event_data.push('\n');
        }
        event_data.push_str(piece);
    }
    SseEventOutcome::Continue
}

pub(super) fn flush_sse_event(
    event_data: &mut String,
    emitted: &mut bool,
    on_chunk: &mut impl FnMut(String),
) -> SseEventOutcome {
    let json = event_data.trim().to_string();
    event_data.clear();
    if json.is_empty() {
        return SseEventOutcome::Continue;
    }
    if json == "[DONE]" {
        return SseEventOutcome::Done;
    }
    if let Some(piece) = extract_gemini_sse_text(&json) {
        *emitted = true;
        on_chunk(piece);
    }
    if let Some(err) = extract_stream_error_or_block(&json) {
        return SseEventOutcome::Error(err);
    }
    SseEventOutcome::Continue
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
    fn accumulates_multiline_data_and_reports_errors_and_blocks() {
        let mut buf = String::new();
        let mut emitted = false;
        let mut chunks = Vec::new();
        let lines = [
            "data: {\"candidates\":[{\"content\":",
            "data: {\"parts\":[{\"text\":\"OK multi\"}]}}]}",
            "",
        ];
        for line in lines {
            let out = feed_sse_line(line, &mut buf, &mut emitted, &mut |c| chunks.push(c));
            assert!(matches!(out, SseEventOutcome::Continue));
        }
        assert!(emitted);
        assert_eq!(chunks, vec!["OK multi"]);

        let err_json = r#"{"error":{"message":"Quota exceeded"}}"#;
        assert!(extract_stream_error_or_block(err_json).unwrap().contains("Quota exceeded"));
        let blocked_json = r#"{"promptFeedback":{"blockReason":"SAFETY"}}"#;
        assert!(extract_stream_error_or_block(blocked_json).unwrap().contains("SAFETY"));
        let safety_finish = r#"{"candidates":[{"finishReason":"SAFETY"}]}"#;
        assert!(extract_stream_error_or_block(safety_finish).unwrap().contains("seguridad"));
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
