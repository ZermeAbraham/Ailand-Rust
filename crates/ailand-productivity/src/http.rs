//! Shared RAII HTTPS client backed by Windows `winhttp.dll` (zero OpenSSL / reqwest).
//! Enforces strict HTTP 2xx status validation and optional manual redirect allowlisting.

use std::ffi::c_void;
use std::ptr;

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetOption,
    WinHttpSetTimeouts, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_OPTION_REDIRECT_POLICY, WINHTTP_OPTION_REDIRECT_POLICY_NEVER,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_LOCATION, WINHTTP_QUERY_STATUS_CODE,
};

const MAX_REDIRECTS: usize = 5;

/// RAII wrapper for WinHTTP `HINTERNET` handles (`WinHttpCloseHandle` on drop).
struct WinHttpHandle(*mut c_void);

impl WinHttpHandle {
    fn from_raw(h: *mut c_void) -> Option<Self> {
        if h.is_null() {
            None
        } else {
            Some(Self(h))
        }
    }

    fn as_raw(&self) -> *mut c_void {
        self.0
    }
}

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

fn split_https_url(url: &str) -> Option<(&str, &str)> {
    let rest = url.strip_prefix("https://")?;
    let idx = rest.find('/')?;
    Some((&rest[..idx], &rest[idx..]))
}

fn query_location_header(req: *mut c_void) -> Option<String> {
    let mut needed = 0u32;
    unsafe {
        let _ = WinHttpQueryHeaders(
            req,
            WINHTTP_QUERY_LOCATION,
            PCWSTR::null(),
            None,
            &mut needed,
            ptr::null_mut(),
        );
        if needed == 0 || needed > 4096 {
            return None;
        }
        let mut buf = vec![0u16; (needed as usize / 2) + 2];
        let mut bytes = (buf.len() * 2) as u32;
        if WinHttpQueryHeaders(
            req,
            WINHTTP_QUERY_LOCATION,
            PCWSTR::null(),
            Some(buf.as_mut_ptr().cast()),
            &mut bytes,
            ptr::null_mut(),
        )
        .is_err()
        {
            return None;
        }
        let units = (bytes as usize / 2).min(buf.len());
        let s = String::from_utf16_lossy(&buf[..units]);
        let clean = s.trim_end_matches('\0').trim().to_string();
        (!clean.is_empty()).then_some(clean)
    }
}

/// Performs a bounded HTTPS GET request validating EVERY redirect hop against `validator`.
pub fn winhttp_get_bytes_validated(
    initial_url: &str,
    accept_header: Option<&str>,
    timeout_ms: i32,
    max_bytes: usize,
    validator: impl Fn(&str) -> bool,
) -> Result<Vec<u8>, String> {
    let mut current = initial_url.to_string();
    let agent = HSTRING::from("AilandNative/5.0 (Windows)");
    let verb = HSTRING::from("GET");
    let headers = accept_header.map(HSTRING::from);

    for _hop in 0..=MAX_REDIRECTS {
        if !validator(&current) {
            return Err("URL o redirección HTTPS no permitida".into());
        }
        let (host_str, path_str) =
            split_https_url(&current).ok_or_else(|| "URL HTTPS inválida".to_string())?;
        let host_w = HSTRING::from(host_str);
        let path_w = HSTRING::from(path_str);

        unsafe {
            let session = WinHttpHandle::from_raw(WinHttpOpen(
                PCWSTR(agent.as_ptr()),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            ))
            .ok_or_else(|| "No se pudo iniciar WinHTTP".to_string())?;
            let _ = WinHttpSetTimeouts(
                session.as_raw(),
                timeout_ms,
                timeout_ms,
                timeout_ms,
                timeout_ms.max(15_000),
            );

            let connect = WinHttpHandle::from_raw(WinHttpConnect(
                session.as_raw(),
                PCWSTR(host_w.as_ptr()),
                443,
                0,
            ))
            .ok_or_else(|| "No se pudo conectar al servidor HTTPS".to_string())?;

            let req = WinHttpHandle::from_raw(WinHttpOpenRequest(
                connect.as_raw(),
                PCWSTR(verb.as_ptr()),
                PCWSTR(path_w.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                ptr::null(),
                WINHTTP_FLAG_SECURE,
            ))
            .ok_or_else(|| "No se pudo crear solicitud HTTPS".to_string())?;

            let policy: u32 = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
            let _ = WinHttpSetOption(
                Some(req.as_raw()),
                WINHTTP_OPTION_REDIRECT_POLICY,
                Some(std::slice::from_raw_parts((&policy as *const u32).cast::<u8>(), 4)),
            );

            let hdr_slice: Option<&[u16]> = headers.as_ref().map(|h| h as &[u16]);
            let ok = WinHttpSendRequest(
                req.as_raw(),
                hdr_slice,
                None,
                0,
                0,
                0,
            )
            .is_ok()
                && WinHttpReceiveResponse(req.as_raw(), ptr::null_mut()).is_ok();
            if !ok {
                return Err("Error de red HTTPS".into());
            }

            let mut status_code: u32 = 0;
            let mut status_len = std::mem::size_of::<u32>() as u32;
            if WinHttpQueryHeaders(
                req.as_raw(),
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some((&mut status_code as *mut u32).cast()),
                &mut status_len,
                ptr::null_mut(),
            )
            .is_err()
            {
                return Err("No se pudo leer el código HTTP".into());
            }

            if matches!(status_code, 301 | 302 | 303 | 307 | 308) {
                let loc = query_location_header(req.as_raw())
                    .ok_or_else(|| "Redirección HTTPS sin Location".to_string())?;
                current = loc;
                continue;
            }
            if !(200..300).contains(&status_code) {
                return Err(format!("Respuesta HTTP inesperada ({status_code})"));
            }

            let mut body = Vec::new();
            let mut buf = [0u8; 8192];
            loop {
                if body.len() >= max_bytes {
                    break;
                }
                let mut read = 0u32;
                let res = WinHttpReadData(
                    req.as_raw(),
                    buf.as_mut_ptr().cast(),
                    buf.len() as u32,
                    &mut read,
                );
                if res.is_err() || read == 0 {
                    break;
                }
                let take = (read as usize).min(max_bytes - body.len());
                body.extend_from_slice(&buf[..take]);
            }
            if body.is_empty() {
                return Err("Respuesta HTTPS vacía".into());
            }
            return Ok(body);
        }
    }
    Err("Demasiadas redirecciones HTTPS".into())
}

/// Performs a bounded HTTPS GET request and returns the UTF-8 body when HTTP 2xx.
pub fn winhttp_get(host: &str, path: &str, timeout_ms: i32, max_bytes: usize) -> Option<String> {
    let url = format!("https://{host}{path}");
    let bytes = winhttp_get_bytes_validated(&url, None, timeout_ms, max_bytes, |u| {
        u.starts_with(&format!("https://{host}/"))
    })
    .ok()?;
    String::from_utf8(bytes).ok()
}
