//! Streaming Gemini SSE client over native `winhttp.dll` (zero OpenSSL, zero reqwest,
//! 256 KB worker stack). Never prints or logs the API key.

use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::thread;

use ailand_core::{extract_json_string_field, json_escape};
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
const GEMINI_PATH: &str = "/v1beta/models/gemini-2.5-flash-lite:streamGenerateContent?alt=sse";

#[derive(Debug, Clone)]
pub enum GeminiStreamEvent {
    Chunk(String),
    Done,
    Error(String),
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
    if api_key.trim().is_empty() {
        return Err("Configura tu Gemini API Key en Configuración → Integraciones".into());
    }
    let body = format!(
        r#"{{"contents":[{{"role":"user","parts":[{{"text":"{}"}}]}}],"generationConfig":{{"maxOutputTokens":512}}}}"#,
        json_escape(prompt.trim())
    );
    let body_bytes = body.as_bytes();
    let headers = HSTRING::from(format!(
        "Content-Type: application/json\r\nx-goog-api-key: {}\r\n",
        api_key.trim()
    ));
    let agent = HSTRING::from("AilandNative/0.1");
    let host = HSTRING::from(GEMINI_HOST);
    let verb = HSTRING::from("POST");
    let path = HSTRING::from(GEMINI_PATH);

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
            let _ = WinHttpCloseHandle(request);
            let _ = WinHttpCloseHandle(connect);
            let _ = WinHttpCloseHandle(session);
            let msg = match status_code {
                401 | 403 => "API Key de Gemini inválida o sin permisos (HTTP 401/403)".into(),
                404 => "Modelo Gemini no disponible (HTTP 404)".into(),
                429 => "Cuota temporal de Gemini alcanzada (HTTP 429)".into(),
                c => format!("Error de Gemini API (HTTP {c})"),
            };
            return Err(msg);
        }

        let mut buf = [0u8; 4096];
        let mut line_buf = String::new();
        let mut emitted = false;

        while !cancel.load(Ordering::Relaxed) {
            let mut read = 0u32;
            let ok = WinHttpReadData(request, buf.as_mut_ptr().cast(), buf.len() as u32, &mut read);
            if ok.is_err() || read == 0 {
                break;
            }
            if let Ok(chunk) = std::str::from_utf8(&buf[..read as usize]) {
                line_buf.push_str(chunk);
                while let Some(pos) = line_buf.find('\n') {
                    let line = line_buf[..pos].trim().to_string();
                    line_buf.drain(..=pos);
                    if let Some(json) = line.strip_prefix("data:") {
                        let json = json.trim();
                        if json == "[DONE]" {
                            break;
                        }
                        if let Some(piece) = extract_json_string_field(json, "text") {
                            if !piece.is_empty() {
                                emitted = true;
                                let _ = tx.send(GeminiStreamEvent::Chunk(piece));
                                post_notify(hwnd_raw, notify_msg);
                            }
                        }
                    }
                }
            }
        }

        let _ = WinHttpCloseHandle(request);
        let _ = WinHttpCloseHandle(connect);
        let _ = WinHttpCloseHandle(session);

        if !cancel.load(Ordering::Relaxed) {
            if !emitted {
                let _ = tx.send(GeminiStreamEvent::Error("Sin respuesta de Gemini".into()));
            } else {
                let _ = tx.send(GeminiStreamEvent::Done);
            }
            post_notify(hwnd_raw, notify_msg);
        }
        Ok(())
    }
}
