//! Rate-limited, redirect-disabled WinHTTP GET client for LRCLIB.

use std::ffi::c_void;
use std::ptr;
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetOption,
    WinHttpSetTimeouts, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_OPTION_REDIRECT_POLICY, WINHTTP_OPTION_REDIRECT_POLICY_NEVER,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
};

const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
const MIN_REQUEST_GAP: Duration = Duration::from_millis(350);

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

pub(super) enum LrcHttpResult {
    Ok(String),
    NotFound,
    TransientError,
}

fn last_request_at() -> &'static Mutex<Option<Instant>> {
    static LAST: OnceLock<Mutex<Option<Instant>>> = OnceLock::new();
    LAST.get_or_init(|| Mutex::new(None))
}

fn wait_rate_limit() {
    let wait = last_request_at()
        .lock()
        .ok()
        .and_then(|g| g.map(|t| MIN_REQUEST_GAP.saturating_sub(t.elapsed())))
        .unwrap_or(Duration::ZERO);
    if !wait.is_zero() {
        thread::sleep(wait);
    }
    if let Ok(mut g) = last_request_at().lock() {
        *g = Some(Instant::now());
    }
}

pub(super) fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for byte in s.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

pub(super) fn winhttp_get_lrclib(path: &str) -> LrcHttpResult {
    winhttp_get_https("lrclib.net", path, 4000)
}

pub(super) fn winhttp_get_https(host_name: &str, path: &str, timeout_ms: i32) -> LrcHttpResult {
    wait_rate_limit();
    let agent = HSTRING::from("AilandNative/5.0 (Windows)");
    let host = HSTRING::from(host_name);
    let verb = HSTRING::from("GET");
    let path_w = HSTRING::from(path);

    unsafe {
        let session = WinHttpHandle(WinHttpOpen(
            PCWSTR(agent.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ));
        if session.0.is_null() {
            return LrcHttpResult::TransientError;
        }
        let _ = WinHttpSetTimeouts(session.0, timeout_ms, timeout_ms, timeout_ms, timeout_ms);
        let no_redirect: u32 = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
        let _ = WinHttpSetOption(
            Some(session.0),
            WINHTTP_OPTION_REDIRECT_POLICY,
            Some(&no_redirect.to_ne_bytes()),
        );

        let connect = WinHttpHandle(WinHttpConnect(session.0, PCWSTR(host.as_ptr()), 443, 0));
        if connect.0.is_null() {
            return LrcHttpResult::TransientError;
        }

        let request = WinHttpHandle(WinHttpOpenRequest(
            connect.0,
            PCWSTR(verb.as_ptr()),
            PCWSTR(path_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            ptr::null(),
            WINHTTP_FLAG_SECURE,
        ));
        if request.0.is_null() {
            return LrcHttpResult::TransientError;
        }

        if WinHttpSendRequest(request.0, None, None, 0, 0, 0).is_err()
            || WinHttpReceiveResponse(request.0, ptr::null_mut()).is_err()
        {
            return LrcHttpResult::TransientError;
        }

        let mut status_code = 0u32;
        let mut status_sz = std::mem::size_of::<u32>() as u32;
        if WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status_code as *mut u32).cast()),
            &mut status_sz,
            ptr::null_mut(),
        )
        .is_err()
        {
            return LrcHttpResult::TransientError;
        }
        if status_code == 404 {
            return LrcHttpResult::NotFound;
        }
        if !(200..300).contains(&status_code) {
            return LrcHttpResult::TransientError;
        }

        let mut body = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            let mut read = 0u32;
            let res = WinHttpReadData(
                request.0,
                buf.as_mut_ptr().cast(),
                buf.len() as u32,
                &mut read,
            );
            if res.is_err() {
                return LrcHttpResult::TransientError;
            }
            if read == 0 {
                break;
            }
            if body.len().saturating_add(read as usize) > MAX_RESPONSE_BYTES {
                return LrcHttpResult::TransientError;
            }
            body.extend_from_slice(&buf[..read as usize]);
        }
        if body.is_empty() {
            return LrcHttpResult::NotFound;
        }
        match String::from_utf8(body) {
            Ok(s) => LrcHttpResult::Ok(s),
            Err(_) => LrcHttpResult::TransientError,
        }
    }
}
