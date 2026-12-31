//! WinHTTP transport layer for `ailand-vault` (TLS 1.2/1.3, no auto-redirects, strict caps,
//! explicit volatile wiping of response buffers).

use std::ffi::c_void;
use std::ptr;

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpCrackUrl, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WinHttpSetOption, WinHttpSetTimeouts, URL_COMPONENTS, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
    WINHTTP_FLAG_SECURE, WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2, WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3,
    WINHTTP_OPEN_REQUEST_FLAGS, WINHTTP_OPTION_REDIRECT_POLICY,
    WINHTTP_OPTION_REDIRECT_POLICY_NEVER, WINHTTP_OPTION_SECURE_PROTOCOLS,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
};

use crate::secret::{wipe, SecretBytes};
use crate::VaultError;

const TLS_12_13_MASK: u32 =
    WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2 | WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3;
const TIMEOUT_MS: i32 = 15_000;

struct WinHttpHandle(*mut c_void);
impl WinHttpHandle {
    fn from_raw(h: *mut c_void) -> Option<Self> {
        (!h.is_null()).then_some(Self(h))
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

fn contains_crlf_or_nul(s: &str) -> bool {
    s.bytes().any(|b| b == b'\r' || b == b'\n' || b == 0)
}

struct CrackedUrl {
    host: String,
    port: u16,
    path_and_query: String,
    is_https: bool,
}

fn crack_url(url: &str) -> Result<CrackedUrl, VaultError> {
    if contains_crlf_or_nul(url) {
        return Err(VaultError::Protocol("Invalid URL characters"));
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
            .map_err(|_| VaultError::Protocol("Invalid server URL"))?;
    }
    let host = String::from_utf16_lossy(&host_buf[..comps.dwHostNameLength as usize]);
    if host.is_empty() {
        return Err(VaultError::Protocol("Missing server host"));
    }
    let path = String::from_utf16_lossy(&path_buf[..comps.dwUrlPathLength as usize]);
    let extra = String::from_utf16_lossy(&extra_buf[..comps.dwExtraInfoLength as usize]);
    let path_and_query = if path.is_empty() {
        format!("/{extra}")
    } else {
        format!("{path}{extra}")
    };
    Ok(CrackedUrl {
        host,
        port: comps.nPort,
        path_and_query,
        is_https: comps.nScheme.0 == 2,
    })
}

pub(crate) fn winhttp_request(
    method: &str,
    url: &str,
    headers: &str,
    body: Option<&[u8]>,
    max_bytes: usize,
) -> Result<(u32, SecretBytes), VaultError> {
    if headers.bytes().any(|b| b == 0) {
        return Err(VaultError::Protocol("Invalid HTTP headers"));
    }
    let parsed = crack_url(url)?;
    let is_local = parsed.host.eq_ignore_ascii_case("localhost") || parsed.host == "127.0.0.1";
    if !parsed.is_https && !is_local {
        return Err(VaultError::Protocol("HTTPS required"));
    }

    let agent = HSTRING::from("AilandNative/5.1 (Vault)");
    let verb = HSTRING::from(method);
    let host_w = HSTRING::from(parsed.host.as_str());
    let path_w = HSTRING::from(parsed.path_and_query.as_str());
    let hdr_w = (!headers.is_empty()).then(|| HSTRING::from(headers));

    let session = unsafe {
        WinHttpHandle::from_raw(WinHttpOpen(
            PCWSTR(agent.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ))
        .ok_or(VaultError::Network("Failed to initialize WinHTTP"))?
    };
    unsafe {
        let _ = WinHttpSetTimeouts(session.0, TIMEOUT_MS, TIMEOUT_MS, TIMEOUT_MS, TIMEOUT_MS);
        let tls_opt = TLS_12_13_MASK.to_le_bytes();
        let _ = WinHttpSetOption(Some(session.0), WINHTTP_OPTION_SECURE_PROTOCOLS, Some(&tls_opt));

        let connect = WinHttpHandle::from_raw(WinHttpConnect(
            session.0,
            PCWSTR(host_w.as_ptr()),
            parsed.port,
            0,
        ))
        .ok_or(VaultError::Network("Failed to connect to server"))?;

        let flags = if parsed.is_https {
            WINHTTP_FLAG_SECURE
        } else {
            WINHTTP_OPEN_REQUEST_FLAGS(0)
        };
        let req = WinHttpHandle::from_raw(WinHttpOpenRequest(
            connect.0,
            PCWSTR(verb.as_ptr()),
            PCWSTR(path_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            ptr::null(),
            flags,
        ))
        .ok_or(VaultError::Network("Failed to create HTTP request"))?;

        let policy = WINHTTP_OPTION_REDIRECT_POLICY_NEVER.to_le_bytes();
        let _ = WinHttpSetOption(Some(req.0), WINHTTP_OPTION_REDIRECT_POLICY, Some(&policy));

        let body_len = body.map(|b| b.len()).unwrap_or(0) as u32;
        let body_ptr = body.map(|b| b.as_ptr().cast::<c_void>());
        let hdr_slice: Option<&[u16]> = hdr_w.as_ref().map(|h| h as &[u16]);
        let ok = WinHttpSendRequest(req.0, hdr_slice, body_ptr, body_len, body_len, 0).is_ok()
            && WinHttpReceiveResponse(req.0, ptr::null_mut()).is_ok();
        if !ok {
            return Err(VaultError::Network("Network request failed"));
        }

        let mut status_code: u32 = 0;
        let mut status_len = std::mem::size_of::<u32>() as u32;
        if WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status_code as *mut u32).cast()),
            &mut status_len,
            ptr::null_mut(),
        )
        .is_err()
        {
            return Err(VaultError::Network("Failed to read HTTP status"));
        }

        let mut out = Vec::new();
        let mut chunk = [0u8; 32 * 1024];
        loop {
            let mut read = 0u32;
            let r = WinHttpReadData(req.0, chunk.as_mut_ptr().cast(), chunk.len() as u32, &mut read);
            if r.is_err() {
                wipe(&mut chunk);
                wipe(&mut out);
                return Err(VaultError::Network("Failed reading HTTP response"));
            }
            if read == 0 {
                break;
            }
            let n = read as usize;
            if out.len().saturating_add(n) > max_bytes {
                wipe(&mut chunk);
                wipe(&mut out);
                return Err(VaultError::Protocol("Response exceeded size limit"));
            }
            out.extend_from_slice(&chunk[..n]);
        }
        wipe(&mut chunk);
        Ok((status_code, SecretBytes::new(out)))
    }
}
