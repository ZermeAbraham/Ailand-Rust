//! Streaming Gemini SSE client over native `winhttp.dll` (zero OpenSSL, zero reqwest,
//! 256 KB worker stack, RAII handles). Supports instant in-flight abort and HTTP 400 retry.

mod sse;

use std::ffi::c_void;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread;

use ailand_core::json_escape;
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetOption,
    WinHttpSetTimeouts, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_OPTION_REDIRECT_POLICY, WINHTTP_OPTION_REDIRECT_POLICY_NEVER,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

pub use sse::extract_gemini_sse_text;
use sse::{
    drain_complete_sse_lines, feed_sse_line, flush_sse_event, format_http_error, SseEventOutcome,
};

const GEMINI_HOST: &str = "generativelanguage.googleapis.com";
const MAX_ERROR_BODY_BYTES: usize = 2048;
const MAX_SSE_RAW_BUF_BYTES: usize = 256 * 1024;
const MAX_OUTPUT_TOKENS: u32 = 1536;

const GEMINI_MODELS: &[(&str, Option<&str>)] = &[
    ("gemini-3.5-flash-lite", Some("minimal")),
    ("gemini-3.8-flash", Some("low")),
    ("gemini-3.6-flash", Some("low")),
];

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

/// Shared cancellation handle that closes the active WinHTTP request handle immediately so
/// blocked `WinHttpReceiveResponse` / `WinHttpReadData` calls wake up without waiting 20 s.
#[derive(Default)]
pub struct GeminiCancel {
    cancelled: AtomicBool,
    active_req: Mutex<Option<isize>>,
}

impl GeminiCancel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
        if let Ok(mut guard) = self.active_req.lock() {
            if let Some(raw) = guard.take() {
                unsafe {
                    let _ = WinHttpCloseHandle(raw as *mut c_void);
                }
            }
        }
    }

    fn attach(&self, req: *mut c_void) -> bool {
        let Ok(mut guard) = self.active_req.lock() else {
            return false;
        };
        if self.is_cancelled() {
            return false;
        }
        *guard = Some(req as isize);
        true
    }
}

/// Guard ensuring the registered WinHTTP request handle is closed exactly once (either here or
/// earlier by `GeminiCancel::cancel()`).
struct AbortableRequestGuard<'a> {
    slot: &'a GeminiCancel,
    fallback: Option<*mut c_void>,
}

impl Drop for AbortableRequestGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.slot.active_req.lock() {
            if let Some(raw) = guard.take() {
                unsafe {
                    let _ = WinHttpCloseHandle(raw as *mut c_void);
                }
                self.fallback = None;
                return;
            }
        }
        if let Some(raw) = self.fallback.take() {
            unsafe {
                let _ = WinHttpCloseHandle(raw);
            }
        }
    }
}

#[derive(Debug, Clone)]
pub enum GeminiStreamEvent {
    Chunk(String),
    Done,
    Error(String),
}

enum AttemptOutcome {
    Streamed,
    RetryWithoutThinking,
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

fn truncate_chars(s: &str, max_chars: usize) -> &str {
    match s.char_indices().nth(max_chars) {
        Some((idx, _)) => &s[..idx],
        None => s,
    }
}

fn build_request_body_turns(
    history: &[(String, String)],
    prompt: &str,
    max_tokens: u32,
    thinking_level: Option<&str>,
) -> String {
    let mut contents = String::with_capacity(256);
    contents.push('[');
    let mut first = true;
    let skip = history.len().saturating_sub(5);
    for (u, m) in history.iter().skip(skip) {
        if !first {
            contents.push(',');
        }
        first = false;
        let eu = json_escape(truncate_chars(u.trim(), 1200));
        let em = json_escape(truncate_chars(m.trim(), 1200));
        contents.push_str(&format!(
            r#"{{"role":"user","parts":[{{"text":"{eu}"}}]}},{{"role":"model","parts":[{{"text":"{em}"}}]}}"#
        ));
    }
    if !first {
        contents.push(',');
    }
    let escaped = json_escape(truncate_chars(prompt.trim(), 6000));
    contents.push_str(&format!(
        r#"{{"role":"user","parts":[{{"text":"{escaped}"}}]}}]"#
    ));
    if let Some(level) = thinking_level {
        format!(
            r#"{{"contents":{contents},"generationConfig":{{"maxOutputTokens":{max_tokens},"thinkingConfig":{{"thinkingLevel":"{level}"}}}}}}"#
        )
    } else {
        format!(
            r#"{{"contents":{contents},"generationConfig":{{"maxOutputTokens":{max_tokens}}}}}"#
        )
    }
}

/// Spawns a cancellable streaming Gemini request on a lightweight 256 KB thread.
pub fn spawn_gemini_sse(
    api_key: String,
    prompt: String,
    cancel: Arc<GeminiCancel>,
    tx: Sender<GeminiStreamEvent>,
    hwnd_raw: isize,
    notify_msg: u32,
) {
    spawn_gemini_sse_turns(api_key, Vec::new(), prompt, cancel, tx, hwnd_raw, notify_msg);
}

/// Spawns a cancellable multi-turn streaming Gemini request (up to 5 ephemeral prior turns).
pub fn spawn_gemini_sse_turns(
    api_key: String,
    history: Vec<(String, String)>,
    prompt: String,
    cancel: Arc<GeminiCancel>,
    tx: Sender<GeminiStreamEvent>,
    hwnd_raw: isize,
    notify_msg: u32,
) {
    let _ = thread::Builder::new()
        .name("ailand-gemini".into())
        .stack_size(256 * 1024)
        .spawn(move || {
            let res = run_gemini_sse(&api_key, &history, &prompt, &cancel, &tx, hwnd_raw, notify_msg);
            if let Err(err) = res {
                if !cancel.is_cancelled() {
                    let _ = tx.send(GeminiStreamEvent::Error(err));
                    post_notify(hwnd_raw, notify_msg);
                }
            }
        });
}

#[allow(clippy::too_many_arguments)]
fn attempt_model_with_fallback(
    key: &str,
    history: &[(String, String)],
    prompt: &str,
    model: &str,
    thinking_level: Option<&str>,
    max_tokens: u32,
    cancel: &GeminiCancel,
    on_chunk: &mut impl FnMut(String),
) -> Result<AttemptOutcome, String> {
    let out = run_single_model_sse(key, history, prompt, model, thinking_level, max_tokens, cancel, on_chunk)?;
    if matches!(out, AttemptOutcome::RetryWithoutThinking) && thinking_level.is_some() {
        return run_single_model_sse(key, history, prompt, model, None, max_tokens, cancel, on_chunk);
    }
    Ok(out)
}

fn run_gemini_sse(
    api_key: &str,
    history: &[(String, String)],
    prompt: &str,
    cancel: &GeminiCancel,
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
        if cancel.is_cancelled() {
            return Ok(());
        }
        let outcome = attempt_model_with_fallback(
            key,
            history,
            prompt,
            model,
            thinking_level,
            MAX_OUTPUT_TOKENS,
            cancel,
            &mut |piece| {
                let _ = tx.send(GeminiStreamEvent::Chunk(piece));
                post_notify(hwnd_raw, notify_msg);
            },
        )?;
        match outcome {
            AttemptOutcome::Streamed => {
                if !cancel.is_cancelled() {
                    let _ = tx.send(GeminiStreamEvent::Done);
                    post_notify(hwnd_raw, notify_msg);
                }
                return Ok(());
            }
            AttemptOutcome::RetryNextModel(err) => last_err = err,
            AttemptOutcome::RetryWithoutThinking => {}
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
    let cancel = GeminiCancel::new();
    let mut last_err = String::from("Sin modelos disponibles");
    for &(model, thinking_level) in GEMINI_MODELS {
        let mut received = 0usize;
        let outcome = attempt_model_with_fallback(
            key,
            &[],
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
            AttemptOutcome::RetryWithoutThinking => {}
            AttemptOutcome::Fatal(err) => return Err(err),
        }
    }
    Err(last_err)
}

fn read_bounded_error_body(request: *mut c_void) -> String {
    let mut body = Vec::new();
    let mut buf = [0u8; 512];
    unsafe {
        while body.len() < MAX_ERROR_BODY_BYTES {
            let mut read = 0u32;
            let ok = WinHttpReadData(request, buf.as_mut_ptr().cast(), buf.len() as u32, &mut read);
            if ok.is_err() || read == 0 {
                break;
            }
            let take = (read as usize).min(MAX_ERROR_BODY_BYTES - body.len());
            body.extend_from_slice(&buf[..take]);
        }
    }
    String::from_utf8_lossy(&body).into_owned()
}

#[allow(clippy::too_many_arguments)]
fn run_single_model_sse(
    api_key: &str,
    history: &[(String, String)],
    prompt: &str,
    model: &str,
    thinking_level: Option<&str>,
    max_tokens: u32,
    cancel: &GeminiCancel,
    on_chunk: &mut impl FnMut(String),
) -> Result<AttemptOutcome, String> {
    if api_key.is_empty() || api_key.bytes().any(|b| b <= 0x20 || b >= 0x7F) {
        return Err("API key de Gemini inválida (contiene caracteres de control o espacios)".into());
    }
    let body = build_request_body_turns(history, prompt, max_tokens, thinking_level);
    let body_bytes = body.as_bytes();
    let headers = HSTRING::from(format!(
        "Content-Type: application/json\r\nx-goog-api-key: {api_key}\r\n"
    ));
    let agent = HSTRING::from("AilandNative/5.0");
    let host = HSTRING::from(GEMINI_HOST);
    let verb = HSTRING::from("POST");
    let path = HSTRING::from(format!("/v1beta/models/{model}:streamGenerateContent?alt=sse"));

    unsafe {
        let session = WinHttpHandle(WinHttpOpen(
            PCWSTR(agent.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ));
        if session.0.is_null() {
            return Err("No se pudo iniciar WinHTTP".into());
        }
        let _ = WinHttpSetTimeouts(session.0, 5000, 5000, 8000, 20000);
        let connect = WinHttpHandle(WinHttpConnect(session.0, PCWSTR(host.as_ptr()), 443, 0));
        if connect.0.is_null() {
            return Err("No se pudo conectar con Gemini API".into());
        }
        let req_raw = WinHttpOpenRequest(
            connect.0,
            PCWSTR(verb.as_ptr()),
            PCWSTR(path.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            ptr::null(),
            WINHTTP_FLAG_SECURE,
        );
        if req_raw.is_null() {
            return Err("No se pudo abrir solicitud HTTPS".into());
        }
        let _req_guard = AbortableRequestGuard {
            slot: cancel,
            fallback: Some(req_raw),
        };
        if !cancel.attach(req_raw) {
            return Ok(AttemptOutcome::Streamed);
        }

        // Prevent WinHTTP from forwarding `x-goog-api-key` on HTTP redirects.
        let policy = WINHTTP_OPTION_REDIRECT_POLICY_NEVER.to_le_bytes();
        WinHttpSetOption(Some(req_raw), WINHTTP_OPTION_REDIRECT_POLICY, Some(&policy))
            .map_err(|_| "No se pudo fijar política de redirección segura".to_string())?;
        let sent = WinHttpSendRequest(
            req_raw,
            Some(&headers),
            Some(body_bytes.as_ptr().cast()),
            body_bytes.len() as u32,
            body_bytes.len() as u32,
            0,
        )
        .is_ok()
            && WinHttpReceiveResponse(req_raw, ptr::null_mut()).is_ok();
        if cancel.is_cancelled() {
            return Ok(AttemptOutcome::Streamed);
        }
        if !sent {
            return Err("Error de red al contactar Gemini API".into());
        }

        let mut status_code = 0u32;
        let mut status_len = std::mem::size_of::<u32>() as u32;
        if WinHttpQueryHeaders(
            req_raw,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status_code as *mut u32).cast()),
            &mut status_len,
            ptr::null_mut(),
        )
        .is_err()
        {
            return Err("No se pudo leer código de estado HTTP de Gemini".into());
        }

        if status_code >= 400 {
            let err_body = read_bounded_error_body(req_raw);
            let low = err_body.to_ascii_lowercase();
            if status_code == 400
                && thinking_level.is_some()
                && (low.contains("thinking") || low.contains("thinkingconfig"))
            {
                return Ok(AttemptOutcome::RetryWithoutThinking);
            }
            let msg = format_http_error(status_code, &err_body, api_key);
            let retry_next = matches!(status_code, 404 | 429 | 500 | 502 | 503 | 504);
            return Ok(if retry_next {
                AttemptOutcome::RetryNextModel(msg)
            } else {
                AttemptOutcome::Fatal(msg)
            });
        }
        if !(200..300).contains(&status_code) {
            return Err(format!("Respuesta HTTP inesperada de Gemini ({status_code})"));
        }

        read_sse_stream(req_raw, cancel, on_chunk)
    }
}

unsafe fn read_sse_stream(
    req_raw: *mut c_void,
    cancel: &GeminiCancel,
    on_chunk: &mut impl FnMut(String),
) -> Result<AttemptOutcome, String> {
    let mut buf = [0u8; 4096];
    let mut raw_buf: Vec<u8> = Vec::with_capacity(4096);
    let mut event_data = String::new();
    let mut emitted = false;
    let mut saw_done = false;
    let mut read_err = false;
    while !cancel.is_cancelled() && !saw_done {
        let mut read = 0u32;
        let ok = WinHttpReadData(req_raw, buf.as_mut_ptr().cast(), buf.len() as u32, &mut read);
        if ok.is_err() {
            read_err = true;
            break;
        }
        if read == 0 {
            break;
        }
        if raw_buf.len().saturating_add(read as usize) > MAX_SSE_RAW_BUF_BYTES {
            return Err("Línea SSE de Gemini excedió el límite de seguridad".into());
        }
        raw_buf.extend_from_slice(&buf[..read as usize]);
        for line in drain_complete_sse_lines(&mut raw_buf) {
            match feed_sse_line(&line, &mut event_data, &mut emitted, on_chunk) {
                SseEventOutcome::Continue => {}
                SseEventOutcome::Done => {
                    saw_done = true;
                    break;
                }
                SseEventOutcome::Error(msg) => {
                    if !emitted {
                        return Ok(AttemptOutcome::Fatal(msg));
                    }
                    saw_done = true;
                    break;
                }
            }
        }
    }
    if cancel.is_cancelled() {
        return Ok(AttemptOutcome::Streamed);
    }
    if read_err {
        return Err("Conexión interrumpida con Gemini".into());
    }
    if !saw_done {
        if !raw_buf.is_empty() {
            let tail = String::from_utf8_lossy(&raw_buf);
            let _ = feed_sse_line(&tail, &mut event_data, &mut emitted, on_chunk);
        }
        if let SseEventOutcome::Error(msg) = flush_sse_event(&mut event_data, &mut emitted, on_chunk) {
            if !emitted {
                return Ok(AttemptOutcome::Fatal(msg));
            }
        }
    }
    if emitted {
        Ok(AttemptOutcome::Streamed)
    } else {
        Ok(AttemptOutcome::RetryNextModel("Sin respuesta de Gemini".into()))
    }
}
