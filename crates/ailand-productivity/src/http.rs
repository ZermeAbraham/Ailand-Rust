//! Shared RAII HTTPS client backed by Windows `winhttp.dll` (zero OpenSSL / reqwest).
//! Enforces TLS 1.2+, strict HTTP 2xx validation, exact size limits, streaming downloads,
//! `WinHttpCrackUrl` parsing, relative redirect resolution, and manual redirect allowlisting.

use std::ffi::c_void;
use std::ptr;

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpCrackUrl, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WinHttpSetOption, WinHttpSetTimeouts, URL_COMPONENTS, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
    WINHTTP_FLAG_SECURE, WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2, WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3,
    WINHTTP_OPTION_REDIRECT_POLICY, WINHTTP_OPTION_REDIRECT_POLICY_NEVER,
    WINHTTP_OPTION_SECURE_PROTOCOLS, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_LOCATION,
    WINHTTP_QUERY_STATUS_CODE,
};

const MAX_REDIRECTS: usize = 5;
const TLS_12_13_MASK: u32 =
    WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2 | WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3;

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

#[derive(Debug, Clone, PartialEq, Eq)]
struct CrackedUrl {
    host: String,
    port: u16,
    path_and_query: String,
    is_https: bool,
}

fn contains_crlf(s: &str) -> bool {
    s.bytes().any(|b| b == b'\r' || b == b'\n' || b == 0)
}

fn validate_optional_headers(headers: Option<&str>) -> Result<(), String> {
    if let Some(h) = headers {
        // Allow trailing \r\n per WinHTTP header line syntax, reject control/NUL chars.
        if h.bytes().any(|b| b == 0) {
            return Err("Encabezados HTTP inválidos".into());
        }
        for line in h.split("\r\n") {
            if line.contains('\r') || line.contains('\n') {
                return Err("Encabezados HTTP contienen CRLF inválido".into());
            }
        }
    }
    Ok(())
}

fn crack_url(url: &str) -> Result<CrackedUrl, String> {
    if contains_crlf(url) {
        return Err("URL inválida (contiene caracteres de control)".into());
    }
    let url_w = HSTRING::from(url);
    let mut host_buf = vec![0u16; 256];
    let mut path_buf = vec![0u16; 2048];
    let mut extra_buf = vec![0u16; 2048];
    let mut comps = URL_COMPONENTS {
        dwStructSize: std::mem::size_of::<URL_COMPONENTS>() as u32,
        lpszHostName: windows::core::PWSTR(host_buf.as_mut_ptr()),
        dwHostNameLength: host_buf.len() as u32,
        lpszUrlPath: windows::core::PWSTR(path_buf.as_mut_ptr()),
        dwUrlPathLength: path_buf.len() as u32,
        lpszExtraInfo: windows::core::PWSTR(extra_buf.as_mut_ptr()),
        dwExtraInfoLength: extra_buf.len() as u32,
        ..Default::default()
    };
    unsafe {
        WinHttpCrackUrl(&url_w, 0, &mut comps)
            .map_err(|_| "URL HTTPS inválida".to_string())?;
    }
    let host = String::from_utf16_lossy(&host_buf[..comps.dwHostNameLength as usize]);
    if host.is_empty() {
        return Err("URL sin host válido".into());
    }
    let path = String::from_utf16_lossy(&path_buf[..comps.dwUrlPathLength as usize]);
    let extra = String::from_utf16_lossy(&extra_buf[..comps.dwExtraInfoLength as usize]);
    let path_and_query = if path.is_empty() {
        format!("/{extra}")
    } else {
        format!("{path}{extra}")
    };
    let is_https = comps.nScheme.0 == 2; // INTERNET_SCHEME_HTTPS
    Ok(CrackedUrl {
        host,
        port: comps.nPort,
        path_and_query,
        is_https,
    })
}

fn resolve_redirect_url(base: &CrackedUrl, location: &str) -> Result<String, String> {
    let loc = location.trim();
    if loc.is_empty() || contains_crlf(loc) {
        return Err("Redirección HTTPS inválida".into());
    }
    if loc.starts_with("https://") || loc.starts_with("http://") {
        return Ok(loc.to_string());
    }
    let scheme = if base.is_https { "https" } else { "http" };
    let authority = if (base.is_https && base.port == 443) || (!base.is_https && base.port == 80) {
        base.host.clone()
    } else {
        format!("{}:{}", base.host, base.port)
    };
    if loc.starts_with("//") {
        return Ok(format!("{scheme}:{loc}"));
    }
    if loc.starts_with('/') {
        return Ok(format!("{scheme}://{authority}{loc}"));
    }
    let base_path = base
        .path_and_query
        .split(['?', '#'])
        .next()
        .unwrap_or("/");
    let dir = match base_path.rfind('/') {
        Some(idx) => &base_path[..=idx],
        None => "/",
    };
    Ok(format!("{scheme}://{authority}{dir}{loc}"))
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

/// Streams a bounded HTTPS GET request into `on_chunk`, validating EVERY redirect hop
/// against `validator`, failing on read errors or responses exceeding `max_bytes`.
pub fn winhttp_get_streaming_validated(
    initial_url: &str,
    accept_header: Option<&str>,
    timeout_ms: i32,
    max_bytes: usize,
    validator: impl Fn(&str) -> bool,
    mut on_chunk: impl FnMut(&[u8]) -> Result<(), String>,
) -> Result<u64, String> {
    validate_optional_headers(accept_header)?;
    let mut current = initial_url.to_string();
    let agent = HSTRING::from("AilandNative/5.0 (Windows)");
    let verb = HSTRING::from("GET");
    let headers = accept_header.map(HSTRING::from);
    let safe_timeout = timeout_ms.max(500);

    let session = unsafe {
        WinHttpHandle::from_raw(WinHttpOpen(
            PCWSTR(agent.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ))
        .ok_or_else(|| "No se pudo iniciar WinHTTP".to_string())?
    };
    unsafe {
        let _ = WinHttpSetTimeouts(
            session.as_raw(),
            safe_timeout,
            safe_timeout,
            safe_timeout,
            safe_timeout,
        );
        let tls_opt = TLS_12_13_MASK.to_le_bytes();
        let _ = WinHttpSetOption(
            Some(session.as_raw()),
            WINHTTP_OPTION_SECURE_PROTOCOLS,
            Some(&tls_opt),
        );
    }

    for _hop in 0..=MAX_REDIRECTS {
        if contains_crlf(&current) || !validator(&current) {
            return Err("URL o redirección HTTPS no permitida".into());
        }
        let parsed = crack_url(&current)?;
        if !parsed.is_https {
            return Err("Solo se permiten conexiones HTTPS".into());
        }
        let host_w = HSTRING::from(parsed.host.as_str());
        let path_w = HSTRING::from(parsed.path_and_query.as_str());

        unsafe {
            let connect = WinHttpHandle::from_raw(WinHttpConnect(
                session.as_raw(),
                PCWSTR(host_w.as_ptr()),
                parsed.port,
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

            let policy = WINHTTP_OPTION_REDIRECT_POLICY_NEVER.to_le_bytes();
            WinHttpSetOption(
                Some(req.as_raw()),
                WINHTTP_OPTION_REDIRECT_POLICY,
                Some(&policy),
            )
            .map_err(|_| "No se pudo fijar política de redirección segura".to_string())?;

            let hdr_slice: Option<&[u16]> = headers.as_ref().map(|h| h as &[u16]);
            let ok = WinHttpSendRequest(req.as_raw(), hdr_slice, None, 0, 0, 0).is_ok()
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
                current = resolve_redirect_url(&parsed, &loc)?;
                continue;
            }
            if !(200..300).contains(&status_code) {
                return Err(format!("Respuesta HTTP inesperada ({status_code})"));
            }

            let mut total: usize = 0;
            let mut buf = [0u8; 32 * 1024];
            loop {
                let mut read = 0u32;
                WinHttpReadData(
                    req.as_raw(),
                    buf.as_mut_ptr().cast(),
                    buf.len() as u32,
                    &mut read,
                )
                .map_err(|_| "Error de lectura en conexión HTTPS".to_string())?;
                if read == 0 {
                    break;
                }
                let n = read as usize;
                let next_total = total
                    .checked_add(n)
                    .ok_or_else(|| "Respuesta HTTPS excedió el límite de tamaño".to_string())?;
                if next_total > max_bytes {
                    return Err("Respuesta HTTPS excedió el límite de tamaño".into());
                }
                on_chunk(&buf[..n])?;
                total = next_total;
            }
            if total == 0 {
                return Err("Respuesta HTTPS vacía".into());
            }
            return Ok(total as u64);
        }
    }
    Err("Demasiadas redirecciones HTTPS".into())
}

/// Performs a bounded HTTPS GET request validating EVERY redirect hop against `validator`.
pub fn winhttp_get_bytes_validated(
    initial_url: &str,
    accept_header: Option<&str>,
    timeout_ms: i32,
    max_bytes: usize,
    validator: impl Fn(&str) -> bool,
) -> Result<Vec<u8>, String> {
    let mut body = Vec::new();
    winhttp_get_streaming_validated(
        initial_url,
        accept_header,
        timeout_ms,
        max_bytes,
        validator,
        |chunk| {
            body.extend_from_slice(chunk);
            Ok(())
        },
    )?;
    Ok(body)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cracks_urls_rejects_crlf_and_resolves_relative_redirects() {
        let base = crack_url("https://api.github.com:8443/repos/a/b/latest?x=1").unwrap();
        assert_eq!(base.host, "api.github.com");
        assert_eq!(base.port, 8443);
        assert_eq!(base.path_and_query, "/repos/a/b/latest?x=1");
        assert!(base.is_https);

        assert!(crack_url("https://example.com/\r\nInjected: 1").is_err());
        assert!(validate_optional_headers(Some("Accept: */*\r\nBad\nHeader")).is_err());
        assert!(validate_optional_headers(Some("Accept: application/json\r\n")).is_ok());

        assert_eq!(
            resolve_redirect_url(&base, "/other/path").unwrap(),
            "https://api.github.com:8443/other/path"
        );
        assert_eq!(
            resolve_redirect_url(&base, "next.bin").unwrap(),
            "https://api.github.com:8443/repos/a/b/next.bin"
        );
        assert_eq!(
            resolve_redirect_url(&base, "https://objects.githubusercontent.com/a").unwrap(),
            "https://objects.githubusercontent.com/a"
        );
    }
}
