//! Streaming Gemini SSE client over native `winhttp.dll` (zero OpenSSL, zero reqwest,
//! 256 KB worker stack, RAII handles). Retries same model without `thinkingConfig` on HTTP 400.

mod sse;

use std::ffi::c_void;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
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
use sse::{drain_complete_sse_lines, format_http_error, handle_sse_line};

const GEMINI_HOST: &str = "generativelanguage.googleapis.com";
const MAX_ERROR_BODY_BYTES: usize = 2048;
const MAX_SSE_RAW_BUF_BYTES: usize = 256 * 1024;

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

fn attempt_model_with_fallback(
    key: &str,
    prompt: &str,
    model: &str,
    thinking_level: Option<&str>,
    max_tokens: u32,
    cancel: &AtomicBool,
    on_chunk: &mut impl FnMut(String),
) -> Result<AttemptOutcome, String> {
    let out = run_single_model_sse(key, prompt, model, thinking_level, max_tokens, cancel, on_chunk)?;
    if matches!(out, AttemptOutcome::RetryWithoutThinking) && thinking_level.is_some() {
        return run_single_model_sse(key, prompt, model, None, max_tokens, cancel, on_chunk);
    }
    Ok(out)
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
        let outcome = attempt_model_with_fallback(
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
    let cancel = AtomicBool::new(false);
    let mut last_err = String::from("Sin modelos disponibles");
    for &(model, thinking_level) in GEMINI_MODELS {
        let mut received = 0usize;
        let outcome = attempt_model_with_fallback(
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

fn run_single_model_sse(
    api_key: &str,
    prompt: &str,
    model: &str,
    thinking_level: Option<&str>,
    max_tokens: u32,
    cancel: &AtomicBool,
    on_chunk: &mut impl FnMut(String),
) -> Result<AttemptOutcome, String> {
    if api_key.is_empty()
        || api_key.bytes().any(|b| b <= 0x20 || b >= 0x7F)
    {
        return Err("API key de Gemini inválida (contiene caracteres de control o espacios)".into());
    }
    let body = build_request_body(prompt, max_tokens, thinking_level);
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
        let request = WinHttpHandle(WinHttpOpenRequest(
            connect.0,
            PCWSTR(verb.as_ptr()),
            PCWSTR(path.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            ptr::null(),
            WINHTTP_FLAG_SECURE,
        ));
        if request.0.is_null() {
            return Err("No se pudo abrir solicitud HTTPS".into());
        }
        // Prevent WinHTTP from forwarding `x-goog-api-key` on HTTP redirects.
        let policy = WINHTTP_OPTION_REDIRECT_POLICY_NEVER.to_le_bytes();
        WinHttpSetOption(
            Some(request.0),
            WINHTTP_OPTION_REDIRECT_POLICY,
            Some(&policy),
        )
        .map_err(|_| "No se pudo fijar política de redirección segura".to_string())?;
        let sent = WinHttpSendRequest(
            request.0,
            Some(&headers),
            Some(body_bytes.as_ptr().cast()),
            body_bytes.len() as u32,
            body_bytes.len() as u32,
            0,
        )
        .is_ok()
            && WinHttpReceiveResponse(request.0, ptr::null_mut()).is_ok();
        if !sent {
            return Err("Error de red al contactar Gemini API".into());
        }

        let mut status_code = 0u32;
        let mut status_len = std::mem::size_of::<u32>() as u32;
        if WinHttpQueryHeaders(
            request.0,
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
            let err_body = read_bounded_error_body(request.0);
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

        let mut buf = [0u8; 4096];
        let mut raw_buf: Vec<u8> = Vec::with_capacity(4096);
        let mut emitted = false;
        let mut saw_done = false;
        let mut read_err = false;
        while !cancel.load(Ordering::Relaxed) && !saw_done {
            let mut read = 0u32;
            let ok = WinHttpReadData(request.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut read);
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
                if handle_sse_line(&line, &mut emitted, on_chunk) {
                    saw_done = true;
                    break;
                }
            }
        }
        if read_err && !cancel.load(Ordering::Relaxed) {
            return Err("Conexión interrumpida con Gemini".into());
        }
        if !cancel.load(Ordering::Relaxed) && !saw_done && !raw_buf.is_empty() {
            let tail = String::from_utf8_lossy(&raw_buf);
            let _ = handle_sse_line(&tail, &mut emitted, on_chunk);
        }
        if cancel.load(Ordering::Relaxed) || emitted {
            Ok(AttemptOutcome::Streamed)
        } else {
            Ok(AttemptOutcome::RetryNextModel("Sin respuesta de Gemini".into()))
        }
    }
}
