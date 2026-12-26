//! Minimal HTTPS GET helper backed by Windows `winhttp.dll` (zero OpenSSL / reqwest).

use std::ptr;

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER,
    WINHTTP_QUERY_STATUS_CODE,
};

/// Performs a bounded HTTPS GET request and returns the UTF-8 body when HTTP 2xx.
pub fn winhttp_get(host: &str, path: &str, timeout_ms: i32, max_bytes: usize) -> Option<String> {
    let agent = HSTRING::from("AilandNative/0.1 (Windows)");
    let host_w = HSTRING::from(host);
    let verb = HSTRING::from("GET");
    let path_w = HSTRING::from(path);

    unsafe {
        let session = WinHttpOpen(
            PCWSTR(agent.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if session.is_null() {
            return None;
        }
        let _ = WinHttpSetTimeouts(session, timeout_ms, timeout_ms, timeout_ms, timeout_ms);

        let connect = WinHttpConnect(session, PCWSTR(host_w.as_ptr()), 443, 0);
        if connect.is_null() {
            let _ = WinHttpCloseHandle(session);
            return None;
        }

        let request = WinHttpOpenRequest(
            connect,
            PCWSTR(verb.as_ptr()),
            PCWSTR(path_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            ptr::null(),
            WINHTTP_FLAG_SECURE,
        );
        if request.is_null() {
            let _ = WinHttpCloseHandle(connect);
            let _ = WinHttpCloseHandle(session);
            return None;
        }

        let mut body = Vec::new();
        let mut status_ok = false;
        let ok = WinHttpSendRequest(request, None, None, 0, 0, 0).is_ok()
            && WinHttpReceiveResponse(request, ptr::null_mut()).is_ok();
        if ok {
            let mut status_code: u32 = 0;
            let mut status_len = std::mem::size_of::<u32>() as u32;
            if WinHttpQueryHeaders(
                request,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some((&mut status_code as *mut u32).cast()),
                &mut status_len,
                ptr::null_mut(),
            )
            .is_ok()
            {
                status_ok = (200..300).contains(&status_code);
            }
            if status_ok {
                let mut buf = [0u8; 4096];
                loop {
                    if body.len() >= max_bytes {
                        break;
                    }
                    let mut read = 0u32;
                    let res = WinHttpReadData(
                        request,
                        buf.as_mut_ptr().cast(),
                        buf.len() as u32,
                        &mut read,
                    );
                    if res.is_err() || read == 0 {
                        break;
                    }
                    let remaining = max_bytes - body.len();
                    let take = (read as usize).min(remaining);
                    body.extend_from_slice(&buf[..take]);
                }
            }
        }

        let _ = WinHttpCloseHandle(request);
        let _ = WinHttpCloseHandle(connect);
        let _ = WinHttpCloseHandle(session);

        if !status_ok || body.is_empty() {
            return None;
        }
        String::from_utf8(body).ok()
    }
}
