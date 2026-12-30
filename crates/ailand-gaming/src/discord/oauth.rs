//! Discord Local RPC OAuth2 token exchange & refresh via Windows `winhttp.dll`.
//! Zero redirects allowed, strict 64 KB response cap, HTTP 2xx check, RAII handles.

use std::ffi::c_void;
use std::ptr;

use ailand_core::parse_json;
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetOption,
    WinHttpSetTimeouts, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_OPTION_REDIRECT_POLICY, WINHTTP_OPTION_REDIRECT_POLICY_NEVER,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
};

const DISCORD_HOST: &str = "discord.com";
const TOKEN_PATH: &str = "/api/oauth2/token";
const MAX_TOKEN_BYTES: usize = 64 * 1024;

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
pub struct DiscordTokens {
    pub access_token: String,
    pub refresh_token: String,
}

fn form_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn post_token_form(body: &str) -> Result<DiscordTokens, String> {
    let agent = HSTRING::from("AilandNative/5.0 (Windows)");
    let host = HSTRING::from(DISCORD_HOST);
    let verb = HSTRING::from("POST");
    let path = HSTRING::from(TOKEN_PATH);
    let headers = HSTRING::from("Content-Type: application/x-www-form-urlencoded\r\n");
    let payload = body.as_bytes();

    unsafe {
        let session = WinHttpHandle(WinHttpOpen(
            PCWSTR(agent.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ));
        if session.0.is_null() {
            return Err("No se pudo iniciar WinHTTP para Discord OAuth2".into());
        }
        let _ = WinHttpSetTimeouts(session.0, 5000, 5000, 6000, 10000);
        let connect = WinHttpHandle(WinHttpConnect(session.0, PCWSTR(host.as_ptr()), 443, 0));
        if connect.0.is_null() {
            return Err("No se pudo conectar con discord.com".into());
        }
        let req = WinHttpHandle(WinHttpOpenRequest(
            connect.0,
            PCWSTR(verb.as_ptr()),
            PCWSTR(path.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            ptr::null(),
            WINHTTP_FLAG_SECURE,
        ));
        if req.0.is_null() {
            return Err("No se pudo crear solicitud OAuth2".into());
        }
        // Strictly block redirects so secrets/auth codes can never leak off-origin.
        let policy: u32 = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
        let _ = WinHttpSetOption(
            Some(req.0),
            WINHTTP_OPTION_REDIRECT_POLICY,
            Some(std::slice::from_raw_parts((&policy as *const u32).cast::<u8>(), 4)),
        );

        let sent = WinHttpSendRequest(
            req.0,
            Some(&headers),
            Some(payload.as_ptr().cast()),
            payload.len() as u32,
            payload.len() as u32,
            0,
        )
        .is_ok()
            && WinHttpReceiveResponse(req.0, ptr::null_mut()).is_ok();

        let mut status_code = 0u32;
        let mut status_sz = 4u32;
        if sent {
            let _ = WinHttpQueryHeaders(
                req.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some((&mut status_code as *mut u32).cast()),
                &mut status_sz,
                ptr::null_mut(),
            );
        }

        let mut out = Vec::new();
        if sent {
            let mut buf = [0u8; 4096];
            loop {
                if out.len() >= MAX_TOKEN_BYTES {
                    break;
                }
                let mut read = 0u32;
                if WinHttpReadData(req.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut read)
                    .is_err()
                    || read == 0
                {
                    break;
                }
                let take = (read as usize).min(MAX_TOKEN_BYTES - out.len());
                out.extend_from_slice(&buf[..take]);
            }
        }

        if !sent {
            return Err("Error de red o timeout OAuth2 Discord (HTTP 0)".into());
        }
        if !(200..300).contains(&status_code) {
            return Err(format!("OAuth2 Discord rechazado (HTTP {status_code})"));
        }
        let text = std::str::from_utf8(&out).map_err(|_| "Respuesta OAuth2 inválida")?;
        let val = parse_json(text).ok_or("JSON OAuth2 inválido")?;
        let access_token = val
            .get("access_token")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let refresh_token = val
            .get("refresh_token")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if access_token.is_empty() {
            return Err("Discord OAuth2 no devolvió access_token".into());
        }
        Ok(DiscordTokens {
            access_token,
            refresh_token,
        })
    }
}

pub fn exchange_code_for_tokens(
    client_id: &str,
    client_secret: &str,
    code: &str,
) -> Result<DiscordTokens, String> {
    if client_id.trim().is_empty() || client_secret.trim().is_empty() || code.trim().is_empty() {
        return Err("Faltan Client ID, Client Secret o código OAuth2".into());
    }
    let body = format!(
        "client_id={}&client_secret={}&grant_type=authorization_code&code={}",
        form_encode(client_id.trim()),
        form_encode(client_secret.trim()),
        form_encode(code.trim()),
    );
    post_token_form(&body)
}

pub fn refresh_access_token(
    client_id: &str,
    client_secret: &str,
    refresh_token: &str,
) -> Result<DiscordTokens, String> {
    if client_id.trim().is_empty()
        || client_secret.trim().is_empty()
        || refresh_token.trim().is_empty()
    {
        return Err("Faltan credenciales para renovar token Discord".into());
    }
    let body = format!(
        "client_id={}&client_secret={}&grant_type=refresh_token&refresh_token={}",
        form_encode(client_id.trim()),
        form_encode(client_secret.trim()),
        form_encode(refresh_token.trim()),
    );
    post_token_form(&body)
}
