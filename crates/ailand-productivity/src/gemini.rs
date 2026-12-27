//! Streaming Gemini SSE client over native `winhttp.dll` (zero OpenSSL, zero reqwest,
//! 256 KB worker stack). Automatically falls back across current Gemini models, decodes
//! UTF-8 per complete SSE line, and surfaces real API error details without leaking keys.

use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::thread;

use ailand_core::{json_escape, parse_json};
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER,
    WINHTTP_QUERY_STATUS_CODE,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

const GEMINI_HOST: &str = "generativelanguage.googleapis.com";
const MAX_ERROR_BODY_BYTES: usize = 2048;

/// Ordered model fallback chain with each model's supported `thinkingLevel`.
const GEMINI_MODELS: &[(&str, Option<&str>)] = &[
    ("gemini-3.5-flash-lite", Some("minimal")),
    ("gemini-3.8-flash", Some("low")),
    ("gemini-2.5-flash-lite", None),
    ("gemini-2.5-flash", None),
];

#[derive(Debug, Clone)]
pub enum GeminiStreamEvent {
    Chunk(String),
    Done,
    Error(String),
}

enum AttemptOutcome {
    Streamed,
    RetryNextModel(String),
    Fatal(String),
}

fn post_notify(hwnd_raw: isize, msg: u32) {
    if hwnd_raw != 0 && msg != 0 {
        unsafe {
            let _ = PostMessageW(
                Some(HWND(hwnd_raw as *mut _)),
                msg,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }
}

fn build_request_body(prompt: &str, max_tokens: u32, thinking_level: Option<&str>) -> String {
    let escaped = json_escape(prompt.trim());
    if let Some(level) = thinking_level {
        format!(
            r#"{{"contents":[{{"role":"user","parts":[{{"text":"{escaped}"}}]}}],"generationConfig":{{"maxOutputTokens":{max_tokens},"thinkingConfig":{{"thinkingLevel":"{level}"}}}}}}"#
        )
    } else {
        format!(
            r#"{{"contents":[{{"role":"user","parts":[{{"text":"{escaped}"}}]}}],"generationConfig":{{"maxOutputTokens":{max_tokens}}}}}"#
        )
    }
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

fn extract_api_error_message(raw_body: &str) -> Option<String> {
    let root = parse_json(raw_body.trim())?;
    let msg = root.get("error")?.get("message")?.as_str()?.trim();
    if msg.is_empty() {
        return None;
    }
    Some(msg.chars().take(180).collect())
}

fn format_http_error(status_code: u32, raw_body: &str, api_key: &str) -> String {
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

/// Drains every complete `\n`-terminated line from `raw_buf` and decodes UTF-8 lossily so
/// multi-byte characters split across `WinHttpReadData` chunks are never dropped.
fn drain_complete_sse_lines(raw_buf: &mut Vec<u8>) -> Vec<String> {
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

fn handle_sse_line(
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

/// Spawns a cancellable streaming Gemini request on a lightweight 256 KB thread.
pub fn spawn_gemini_sse(
    api_key: String,
    prompt: String,
    cancel: Arc<AtomicBool>,
    tx: Sender<GeminiStreamEvent>,
    hwnd_raw: isize,
    notify_msg: u32,
) {
    let _ = thread::Builder::new()
        .name("ailand-gemini".into())
        .stack_size(256 * 1024)
        .spawn(move || {
            let res = run_gemini_sse(&api_key, &prompt, &cancel, &tx, hwnd_raw, notify_msg);
            if let Err(err) = res {
                if !cancel.load(Ordering::Relaxed) {
                    let _ = tx.send(GeminiStreamEvent::Error(err));
                    post_notify(hwnd_raw, notify_msg);
                }
            }
        });
}

fn run_gemini_sse(
    api_key: &str,
    prompt: &str,
    cancel: &AtomicBool,
    tx: &Sender<GeminiStreamEvent>,
    hwnd_raw: isize,
    notify_msg: u32,
) -> Result<(), String> {
    let key = api_key.trim();
    if key.is_empty() {
        return Err("Configura tu Gemini API Key en Configuración → Integraciones".into());
    }
    let mut last_err = String::from("No se encontró un modelo Gemini disponible");
    for &(model, thinking_level) in GEMINI_MODELS {
        if cancel.load(Ordering::Relaxed) {
            return Ok(());
        }
        let outcome = run_single_model_sse(
            key,
            prompt,
            model,
            thinking_level,
            512,
            cancel,
            &mut |piece| {
                let _ = tx.send(GeminiStreamEvent::Chunk(piece));
                post_notify(hwnd_raw, notify_msg);
            },
        )?;
        match outcome {
            AttemptOutcome::Streamed => {
                if !cancel.load(Ordering::Relaxed) {
                    let _ = tx.send(GeminiStreamEvent::Done);
                    post_notify(hwnd_raw, notify_msg);
                }
                return Ok(());
            }
            AttemptOutcome::RetryNextModel(err) => last_err = err,
            AttemptOutcome::Fatal(err) => return Err(err),
        }
    }
    Err(last_err)
}

/// Safe non-streaming diagnostic probe over the real `winhttp.dll` path (never logs the key).
pub fn probe_gemini_once(api_key: &str) -> Result<String, String> {
    let key = api_key.trim();
    if key.is_empty() {
        return Err("Falta Gemini API Key".into());
    }
    let cancel = AtomicBool::new(false);
    let mut last_err = String::from("Sin modelos disponibles");
    for &(model, thinking_level) in GEMINI_MODELS {
        let mut received = 0usize;
        let outcome = run_single_model_sse(
            key,
            "Responde solo OK",
            model,
            thinking_level,
            16,
            &cancel,
            &mut |piece| received += piece.len(),
        )?;
        match outcome {
            AttemptOutcome::Streamed => {
                return Ok(format!("HTTP 200 · {model} ({received} bytes)"));
            }
            AttemptOutcome::RetryNextModel(err) => last_err = err,
            AttemptOutcome::Fatal(err) => return Err(err),
        }
    }
    Err(last_err)
}

fn read_bounded_error_body(request: *mut std::ffi::c_void) -> String {
    let mut body = Vec::new();
    let mut buf = [0u8; 512];
    unsafe {
        while body.len() < MAX_ERROR_BODY_BYTES {
            let mut read = 0u32;
            let ok = WinHttpReadData(
                request,
                buf.as_mut_ptr().cast(),
                buf.len() as u32,
                &mut read,
            );
            if ok.is_err() || read == 0 {
                break;
            }
            let take = (read as usize).min(MAX_ERROR_BODY_BYTES - body.len());
            body.extend_from_slice(&buf[..take]);
        }
    }
    String::from_utf8_lossy(&body).into_owned()
}

fn run_single_model_sse(
    api_key: &str,
    prompt: &str,
    model: &str,
    thinking_level: Option<&str>,
    max_tokens: u32,
    cancel: &AtomicBool,
    on_chunk: &mut impl FnMut(String),
) -> Result<AttemptOutcome, String> {
    let body = build_request_body(prompt, max_tokens, thinking_level);
    let body_bytes = body.as_bytes();
    let headers = HSTRING::from(format!(
        "Content-Type: application/json\r\nx-goog-api-key: {api_key}\r\n"
    ));
    let agent = HSTRING::from("AilandNative/5.0");
    let host = HSTRING::from(GEMINI_HOST);
    let verb = HSTRING::from("POST");
    let path = HSTRING::from(format!(
        "/v1beta/models/{model}:streamGenerateContent?alt=sse"
    ));

    unsafe {
        let session = WinHttpOpen(
            PCWSTR(agent.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if session.is_null() {
            return Err("No se pudo iniciar WinHTTP".into());
        }
        let _ = WinHttpSetTimeouts(session, 5000, 5000, 8000, 20000);

        let connect = WinHttpConnect(session, PCWSTR(host.as_ptr()), 443, 0);
        if connect.is_null() {
            let _ = WinHttpCloseHandle(session);
            return Err("No se pudo conectar con Gemini API".into());
        }

        let request = WinHttpOpenRequest(
            connect,
            PCWSTR(verb.as_ptr()),
            PCWSTR(path.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            ptr::null(),
            WINHTTP_FLAG_SECURE,
        );
        if request.is_null() {
            let _ = WinHttpCloseHandle(connect);
            let _ = WinHttpCloseHandle(session);
            return Err("No se pudo abrir solicitud HTTPS".into());
        }

        let sent = WinHttpSendRequest(
            request,
            Some(&headers),
            Some(body_bytes.as_ptr().cast()),
            body_bytes.len() as u32,
            body_bytes.len() as u32,
            0,
        )
        .is_ok()
            && WinHttpReceiveResponse(request, ptr::null_mut()).is_ok();

        if !sent {
            let _ = WinHttpCloseHandle(request);
            let _ = WinHttpCloseHandle(connect);
            let _ = WinHttpCloseHandle(session);
            return Err("Error de red al contactar Gemini API".into());
        }

        let mut status_code = 0u32;
        let mut status_len = std::mem::size_of::<u32>() as u32;
        let _ = WinHttpQueryHeaders(
            request,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status_code as *mut u32).cast()),
            &mut status_len,
            ptr::null_mut(),
        );

        if status_code >= 400 {
            let err_body = read_bounded_error_body(request);
            let _ = WinHttpCloseHandle(request);
            let _ = WinHttpCloseHandle(connect);
            let _ = WinHttpCloseHandle(session);
            let msg = format_http_error(status_code, &err_body, api_key);
            let retry_next = matches!(status_code, 404 | 429 | 500 | 502 | 503 | 504)
                || (status_code == 400 && err_body.to_ascii_lowercase().contains("thinking"));
            return Ok(if retry_next {
                AttemptOutcome::RetryNextModel(msg)
            } else {
                AttemptOutcome::Fatal(msg)
            });
        }

        let mut buf = [0u8; 4096];
        let mut raw_buf: Vec<u8> = Vec::with_capacity(4096);
        let mut emitted = false;
        let mut saw_done = false;

        while !cancel.load(Ordering::Relaxed) && !saw_done {
            let mut read = 0u32;
            let ok = WinHttpReadData(
                request,
                buf.as_mut_ptr().cast(),
                buf.len() as u32,
                &mut read,
            );
            if ok.is_err() || read == 0 {
                break;
            }
            raw_buf.extend_from_slice(&buf[..read as usize]);
            for line in drain_complete_sse_lines(&mut raw_buf) {
                if handle_sse_line(&line, &mut emitted, on_chunk) {
                    saw_done = true;
                    break;
                }
            }
        }

        if !cancel.load(Ordering::Relaxed) && !saw_done && !raw_buf.is_empty() {
            let tail = String::from_utf8_lossy(&raw_buf);
            let _ = handle_sse_line(&tail, &mut emitted, on_chunk);
        }

        let _ = WinHttpCloseHandle(request);
        let _ = WinHttpCloseHandle(connect);
        let _ = WinHttpCloseHandle(session);

        if cancel.load(Ordering::Relaxed) || emitted {
            Ok(AttemptOutcome::Streamed)
        } else {
            Ok(AttemptOutcome::RetryNextModel("Sin respuesta de Gemini".into()))
        }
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
        // "café\n" split right inside UTF-8 bytes of 'é' (0xC3 0xA9).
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
